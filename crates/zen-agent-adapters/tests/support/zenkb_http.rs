#![allow(dead_code)]
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
pub const INSTANCE: &str = "11111111-1111-4111-8111-111111111111";
pub const COLLECTION: &str = "22222222-2222-4222-8222-222222222222";
pub const DOCUMENT: &str = "33333333-3333-4333-8333-333333333333";
pub const REVISION: &str = "44444444-4444-4444-8444-444444444444";
pub const CHUNK_SET: &str = "55555555-5555-4555-8555-555555555555";
pub const CHUNK: &str = "66666666-6666-4666-8666-666666666666";
pub const TEXT: &str = "质保维修 ZK-2048\n有效期两年。";
pub fn locator() -> Value {
    json!({"start_char":0,"end_char":TEXT.chars().count(),"start_line":1,"end_line":2,"page_start":null,"page_end":null})
}
pub fn citation() -> Value {
    json!({"reference":format!("fixture-native.{}", "x".repeat(1024)),"key_id":"fixture-key","schema_version":1,"instance_id":INSTANCE,"collection_id":COLLECTION,"document_id":DOCUMENT,"revision_id":REVISION,"chunk_id":CHUNK,"text_hash":format!("{:x}",Sha256::digest(TEXT.as_bytes())),"locator":locator(),"version_uri":format!("zenkb://{INSTANCE}/documents/{DOCUMENT}/revisions/{REVISION}#chunk={CHUNK}")})
}
pub fn search_fixture() -> Value {
    let c = citation();
    json!({"request_id":"fixture-search","index_generation":CHUNK_SET,"status":"ok","duration_ms":1.0,"warnings":[],"truncated":false,"hits":[{"collection_id":COLLECTION,"document_id":DOCUMENT,"revision_id":REVISION,"chunk_set_id":CHUNK_SET,"chunk_id":CHUNK,"title":"质保说明","text":TEXT,"text_hash":c["text_hash"],"locator":locator(),"citation":c,"rank":1,"ranking_method":"qwen3_reranker","rerank_score":3.5,"semantic_score":0.8,"lexical_score":0.5,"fusion_score":0.03,"truncated":false}]})
}
pub fn resolve_fixture() -> Value {
    let c = citation();
    json!({"request_id":"fixture-resolve","collection_id":COLLECTION,"document_id":DOCUMENT,"revision_id":REVISION,"chunk_set_id":CHUNK_SET,"chunk_id":CHUNK,"text":TEXT,"text_hash":c["text_hash"],"locator":locator(),"citation":c,"neighbors":[],"superseded":false,"current_revision_id":REVISION,"truncated":false})
}
pub fn capabilities_fixture() -> Value {
    let ready = json!({"implemented":true,"ready":true,"reason":null});
    json!({"request_id":"fixture-capabilities","service_name":"ZenKB","service_version":"0.1.0.dev0","contract_version":"2.0","instance_id":INSTANCE,"features":{"search":ready,"citations":ready,"collections":ready,"client_authentication":ready},"limits":{"query_bytes":4096,"max_top_k":30,"search_text_bytes":262144,"search_response_bytes":524288,"max_fetch_bytes":65536,"max_deadline_ms":30000},"index_generation":CHUNK_SET,"embedding_profile_id":REVISION,"readiness":{"retrieval":ready,"management":ready},"diagnostics":{}})
}

use anyhow::{bail, Result};
use async_trait::async_trait;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex, RwLock,
    },
};
use time::{Duration, OffsetDateTime};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Notify,
    task::{JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::{
    parse_zenkb_configs, SqliteRuntimeStateStore, ValidatedZenKbConfig,
    ZenKbKnowledgeBackendChecker, ZenKbKnowledgeRetriever, ZenKbTransport,
};
use zen_agent_domain::*;
use zen_agent_ports::*;

pub struct TestCredentials {
    pub token: RwLock<Option<String>>,
    pub scope: RwLock<CredentialScope>,
    pub resolutions: AtomicUsize,
    pub resolution_gate: Mutex<Option<Arc<ResponseGate>>>,
}
#[async_trait]
impl CredentialPoolPort for TestCredentials {
    async fn resolve_secret(&self, _: CredentialLookupRequest) -> Result<ResolvedCredentialSecret> {
        self.resolutions.fetch_add(1, Ordering::SeqCst);
        let gate = self.resolution_gate.lock().unwrap().clone();
        if let Some(gate) = gate {
            gate.started.notify_one();
            gate.release.notified().await;
        }
        match self.token.read().unwrap().clone() {
            Some(value) => Ok(ResolvedCredentialSecret::new(value)),
            None => bail!("synthetic credential missing"),
        }
    }
    async fn get_metadata(
        &self,
        r: CredentialLookupRequest,
    ) -> Result<Option<CredentialMetadataSnapshot>> {
        Ok(Some(CredentialMetadataSnapshot {
            credential_ref: r.credential_ref,
            kind: CredentialKind::BearerToken,
            scope: *self.scope.read().unwrap(),
            source: CredentialSource::Env,
            state: if self.token.read().unwrap().is_some() {
                CredentialState::Configured
            } else {
                CredentialState::Missing
            },
            redaction_marker: "redacted".into(),
            missing_env_key: None,
            last_checked_at: None,
            rotation_hint: None,
            reason_code: None,
        }))
    }
    async fn list_metadata(
        &self,
        _: CredentialReadinessQuery,
    ) -> Result<Vec<CredentialMetadataSnapshot>> {
        Ok(Vec::new())
    }
    async fn readiness_snapshot(
        &self,
        _: CredentialReadinessQuery,
    ) -> Result<CredentialReadinessSnapshot> {
        Ok(CredentialReadinessSnapshot::from_metadata(Vec::new()))
    }
}

#[derive(Default)]
pub struct ResponseGate {
    pub started: Notify,
    pub release: Notify,
    pub closed: Notify,
}
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
    pub chunked: bool,
    pub advertised_length: Option<usize>,
    pub gate: Option<(bool, Arc<ResponseGate>)>,
}
impl Response {
    pub fn json(status: u16, value: Value) -> Self {
        Self::raw(status, serde_json::to_vec(&value).unwrap())
    }
    pub fn raw(status: u16, body: Vec<u8>) -> Self {
        Self {
            status,
            body,
            headers: Vec::new(),
            chunked: false,
            advertised_length: None,
            gate: None,
        }
    }
    pub fn slow(headers: bool, gate: Arc<ResponseGate>) -> Self {
        let mut response = Self::json(200, capabilities_fixture());
        response.gate = Some((headers, gate));
        response
    }
}
#[derive(Clone)]
pub struct RecordedRequest {
    pub method: String,
    pub path: String,
    pub authorization_matches: bool,
    pub body: Value,
}
struct HttpState {
    credentials: Arc<TestCredentials>,
    queues: Mutex<BTreeMap<String, VecDeque<Response>>>,
    requests: Mutex<Vec<RecordedRequest>>,
    count: AtomicUsize,
}

pub struct HttpCase {
    pub config: Arc<ValidatedZenKbConfig>,
    pub credentials: Arc<TestCredentials>,
    pub trust: Arc<SqliteRuntimeStateStore>,
    root: tempfile::TempDir,
    state: Arc<HttpState>,
    shutdown: CancellationToken,
    server: Option<JoinHandle<Result<()>>>,
    address: std::net::SocketAddr,
    retriever: Arc<ZenKbKnowledgeRetriever>,
}
impl HttpCase {
    pub async fn prime_search(&self) -> Result<KnowledgeReference> {
        Ok(self
            .retriever()
            .search(self.query())
            .await?
            .hits
            .remove(0)
            .citation
            .reference)
    }
    pub fn fetch_request(&self, reference: KnowledgeReference) -> KnowledgeFetchRequest {
        KnowledgeFetchRequest {
            scope: None,
            reference,
            deadline: self.deadline(),
        }
    }
    pub fn profile_path(&self) -> std::path::PathBuf {
        self.root.path().join("profile")
    }

    pub async fn start() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let root = tempfile::tempdir()?;
        let profile = root.path().join("profile");
        let workspace = root.path().join("workspace");
        std::fs::create_dir_all(profile.join("knowledge"))?;
        std::fs::create_dir_all(&workspace)?;
        let text = include_str!("../../../../examples/knowledge/zenkb.toml")
            .replace("127.0.0.1:8768", &address.to_string());
        std::fs::write(profile.join("knowledge/kb.toml"), text)?;
        let config = parse_zenkb_configs(&profile, &workspace)?
            .effective
            .into_values()
            .next()
            .expect("fixture config");
        let trust = Arc::new(
            SqliteRuntimeStateStore::connect_v0200_fenced(
                &root.path().join("trust.sqlite"),
                ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
            )
            .await?,
        );
        trust.upsert_trust_policy(trusted_policy(&config)?).await?;
        let credentials = Arc::new(TestCredentials {
            token: RwLock::new(Some("synthetic-zenkb-client-key".into())),
            scope: RwLock::new(CredentialScope::Knowledge),
            resolutions: AtomicUsize::new(0),
            resolution_gate: Default::default(),
        });
        let state = Arc::new(HttpState {
            credentials: credentials.clone(),
            queues: Default::default(),
            requests: Default::default(),
            count: AtomicUsize::new(0),
        });
        let shutdown = CancellationToken::new();
        let server = spawn_listener(listener, state.clone(), shutdown.clone());
        let retriever = Arc::new(ZenKbKnowledgeRetriever::new(
            config.clone(),
            workspace,
            credentials.clone(),
            trust.clone(),
        )?);
        Ok(Self {
            retriever,
            config,
            credentials,
            trust,
            root,
            state,
            shutdown,
            server: Some(server),
            address,
        })
    }
    pub fn transport(&self) -> ZenKbTransport {
        ZenKbTransport::new(
            self.config.clone(),
            self.credentials.clone(),
            self.trust.clone(),
        )
        .unwrap()
    }
    pub fn checker(&self) -> ZenKbKnowledgeBackendChecker {
        self.checker_for(self.config.clone())
    }
    pub fn checker_for(&self, config: Arc<ValidatedZenKbConfig>) -> ZenKbKnowledgeBackendChecker {
        ZenKbKnowledgeBackendChecker::new(
            config,
            self.root.path().join("workspace"),
            self.credentials.clone(),
            self.trust.clone(),
        )
        .unwrap()
    }
    pub fn retriever(&self) -> Arc<ZenKbKnowledgeRetriever> {
        self.retriever.clone()
    }
    pub fn retriever_for(&self, config: Arc<ValidatedZenKbConfig>) -> Arc<ZenKbKnowledgeRetriever> {
        Arc::new(
            ZenKbKnowledgeRetriever::new(
                config,
                self.root.path().join("workspace"),
                self.credentials.clone(),
                self.trust.clone(),
            )
            .unwrap(),
        )
    }
    pub fn query(&self) -> KnowledgeQuery {
        KnowledgeQuery::new(
            self.scope(),
            KnowledgeQueryText::new("质保维修 ZK-2048").unwrap(),
            vec![self.backend_id()],
            Vec::new(),
            KnowledgeMetadata::empty(),
            8,
            1024,
            self.deadline(),
        )
        .unwrap()
    }
    pub fn reference(&self) -> KnowledgeReference {
        let c = citation();
        KnowledgeReference {
            backend_id: self.backend_id(),
            source_id: KnowledgeSourceId::new(COLLECTION).unwrap(),
            document_id: KnowledgeDocumentId::new(DOCUMENT).unwrap(),
            chunk_id: Some(KnowledgeChunkId::new(CHUNK).unwrap()),
            uri: Some(KnowledgeUri::new(c["version_uri"].as_str().unwrap()).unwrap()),
            content_digest: Some(
                KnowledgeContentDigest::from_sha256_hex(c["text_hash"].as_str().unwrap()).unwrap(),
            ),
        }
    }
    pub fn scope(&self) -> KnowledgeRequestScope {
        KnowledgeRequestScope::from_trusted_context(
            WorkspaceId("m4-fixture".into()),
            std::fs::canonicalize(self.root.path().join("workspace")).unwrap(),
            None,
            KnowledgeRequestOrigin::Operator,
            [self.backend_id()],
        )
        .unwrap()
    }
    pub fn backend_id(&self) -> KnowledgeBackendId {
        self.config.backend_id.clone()
    }
    pub fn deadline(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc() + Duration::seconds(5)
    }
    pub fn enqueue(&self, path: &str, response: Response) {
        self.state
            .queues
            .lock()
            .unwrap()
            .entry(path.into())
            .or_default()
            .push_back(response);
    }
    pub fn enqueue_capabilities(&self, status: u16, value: Value) {
        self.enqueue("/api/v1/capabilities", Response::json(status, value));
    }
    pub fn enqueue_collections(&self, status: u16, value: Value) {
        self.enqueue("/api/v1/collections", Response::json(status, value));
    }
    pub fn enqueue_search(&self, status: u16, value: Value) {
        self.enqueue("/api/v1/search", Response::json(status, value));
    }
    pub fn enqueue_resolve(&self, status: u16, value: Value) {
        self.enqueue("/api/v1/citations/resolve", Response::json(status, value));
    }
    pub fn request_count(&self) -> usize {
        self.state.count.load(Ordering::SeqCst)
    }
    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.state.requests.lock().unwrap().clone()
    }
    pub fn capabilities_fixture(&self) -> Value {
        capabilities_fixture()
    }
    pub fn search_fixture(&self) -> Value {
        search_fixture()
    }
    pub fn resolve_fixture(&self) -> Value {
        resolve_fixture()
    }
    pub async fn stop(&mut self) -> Result<()> {
        self.shutdown.cancel();
        if let Some(server) = self.server.take() {
            server.await??;
        }
        Ok(())
    }
    pub async fn restart(&mut self) -> Result<()> {
        anyhow::ensure!(self.server.is_none(), "fixture listener still running");
        let listener = TcpListener::bind(self.address).await?;
        self.shutdown = CancellationToken::new();
        self.server = Some(spawn_listener(
            listener,
            self.state.clone(),
            self.shutdown.clone(),
        ));
        Ok(())
    }
    pub async fn close(mut self) -> Result<()> {
        self.stop().await
    }
}
pub fn trusted_policy(config: &ValidatedZenKbConfig) -> Result<ExternalSourceTrustPolicy> {
    ExternalSourceTrustPolicy::new(
        config.trust_policy_ref.clone(),
        ExternalSourceKind::Knowledge,
        ExternalSourceId::new(config.backend_id.as_str())?,
        vec![CredentialScope::Knowledge],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Http],
        true,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        None,
        None,
        ExternalSourceTrustReadinessState::Trusted,
    )
}
pub fn collections_page(ids: &[&str], cursor: Option<&str>) -> Value {
    json!({"request_id":"fixture-collections","items":ids.iter().map(|id|json!({"request_id":"fixture-collection","id":id,"title":"Fixture collection","state":"active","created_at":"2026-10-31T00:00:00Z","updated_at":"2026-10-31T00:00:00Z"})).collect::<Vec<_>>(),"next_cursor":cursor})
}
pub fn error(code: &str) -> Value {
    json!({"request_id":"fixture-error","error":{"code":code,"message":"synthetic sensitive body must stay private","retryable":false,"details":{}}})
}
async fn gate_wait(stream: &mut TcpStream, gate: &ResponseGate) -> Result<bool> {
    gate.started.notify_one();
    let mut byte = [0u8; 1];
    tokio::select! {_=gate.release.notified()=>Ok(true),result=stream.read(&mut byte)=>{if result?==0{gate.closed.notify_one();}Ok(false)}}
}
async fn serve(mut stream: TcpStream, state: Arc<HttpState>) -> Result<()> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut buffer).await?;
        if n == 0 {
            return Ok(());
        }
        bytes.extend_from_slice(&buffer[..n]);
        if bytes.len() > 1048576 {
            bail!("fixture request too large");
        }
        if let Some(i) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let header = std::str::from_utf8(&bytes[..header_end])?.to_owned();
    let mut start = header.lines().next().unwrap().split_whitespace();
    let method = start.next().unwrap().to_owned();
    let target = start.next().unwrap().to_owned();
    let length = header
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    while bytes.len() - header_end < length {
        let n = stream.read(&mut buffer).await?;
        if n == 0 {
            bail!("fixture request closed");
        }
        bytes.extend_from_slice(&buffer[..n]);
    }
    let authorization_matches = header
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
        .is_some_and(|(_, value)| {
            state
                .credentials
                .token
                .read()
                .unwrap()
                .as_ref()
                .is_some_and(|expected| value.trim() == format!("Bearer {expected}"))
        });
    let body =
        serde_json::from_slice(&bytes[header_end..header_end + length]).unwrap_or(Value::Null);
    let path = target.split('?').next().unwrap().to_owned();
    state.requests.lock().unwrap().push(RecordedRequest {
        method,
        path: target,
        authorization_matches,
        body,
    });
    state.count.fetch_add(1, Ordering::SeqCst);
    let queued = state
        .queues
        .lock()
        .unwrap()
        .get_mut(&path)
        .and_then(VecDeque::pop_front);
    let response = queued.unwrap_or_else(|| {
        Response::json(
            200,
            match path.as_str() {
                "/api/v1/capabilities" => capabilities_fixture(),
                "/api/v1/collections" => collections_page(&[COLLECTION], None),
                "/api/v1/search" => search_fixture(),
                "/api/v1/citations/resolve" => resolve_fixture(),
                _ => error("resource_unavailable"),
            },
        )
    });
    if let Some((true, gate)) = &response.gate {
        if !gate_wait(&mut stream, gate).await? {
            return Ok(());
        }
    }
    let mut headers = format!(
        "HTTP/1.1 {} Fixture\r\nContent-Type: application/json\r\nConnection: close\r\n",
        response.status
    );
    if response.chunked {
        headers.push_str("Transfer-Encoding: chunked\r\n");
    } else {
        headers.push_str(&format!(
            "Content-Length: {}\r\n",
            response.advertised_length.unwrap_or(response.body.len())
        ));
    }
    for (name, value) in response.headers {
        headers.push_str(&format!("{name}: {value}\r\n"));
    }
    headers.push_str("\r\n");
    stream.write_all(headers.as_bytes()).await?;
    if let Some((false, gate)) = &response.gate {
        if !gate_wait(&mut stream, gate).await? {
            return Ok(());
        }
    }
    if response.chunked {
        for chunk in response.body.chunks(8192) {
            stream
                .write_all(format!("{:x}\r\n", chunk.len()).as_bytes())
                .await?;
            stream.write_all(chunk).await?;
            stream.write_all(b"\r\n").await?;
        }
        stream.write_all(b"0\r\n\r\n").await?;
    } else {
        stream.write_all(&response.body).await?;
    }
    stream.shutdown().await?;
    Ok(())
}

fn spawn_listener(
    listener: TcpListener,
    server_state: Arc<HttpState>,
    stop: CancellationToken,
) -> JoinHandle<Result<()>> {
    tokio::spawn(async move {
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                _=stop.cancelled()=>break,
                accepted=listener.accept()=>{let (stream,_)=accepted?;let state=server_state.clone();connections.spawn(async move{let _=serve(stream,state).await;});},
                _=connections.join_next(),if !connections.is_empty()=>{}
            }
        }
        connections.abort_all();
        while connections.join_next().await.is_some() {}
        Ok(())
    })
}
