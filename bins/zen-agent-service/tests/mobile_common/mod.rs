#![allow(dead_code)]
use anyhow::{anyhow, Result};
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde_json::{json, Value};
use std::{
    net::SocketAddr,
    process::Stdio,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::Semaphore,
};
use tokio_rustls::{
    rustls::{
        pki_types::{CertificateDer, PrivatePkcs8KeyDer},
        ServerConfig,
    },
    TlsAcceptor,
};
const FIXTURE_CA: &[u8] =
    include_bytes!("../../../../crates/zen-agent-adapters/tests/fixtures/mobile/ca.der");
const FIXTURE_CERT: &[u8] =
    include_bytes!("../../../../crates/zen-agent-adapters/tests/fixtures/mobile/tls-cert.der");
const FIXTURE_TLS_KEY: &[u8] =
    include_bytes!("../../../../crates/zen-agent-adapters/tests/fixtures/mobile/tls-key.der");
const FIXTURE_RSA: &[u8] =
    include_bytes!("../../../../crates/zen-agent-adapters/tests/fixtures/mobile/rs256-private.der");
const FIXTURE_JWK: &str =
    include_str!("../../../../crates/zen-agent-adapters/tests/fixtures/mobile/public-jwk.json");
pub struct ModelControl {
    pub calls: AtomicUsize,
    pub finished: AtomicUsize,
    pub entered: Semaphore,
    pub release: Semaphore,
}
/// Observe the lifetime of the actual simulated backend operation, including peer disconnect.
struct ModelOperation(Arc<ModelControl>);
impl Drop for ModelOperation {
    fn drop(&mut self) {
        self.0.finished.fetch_add(1, Ordering::SeqCst);
    }
}
pub struct Fixture {
    pub dir: TempDir,
    pub layout: zen_agent_core::LocalProfileLayout,
    pub http: SocketAddr,
    pub grpc: SocketAddr,
    pub token: String,
    pub model: Arc<ModelControl>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.model.release.add_permits(100);
        for task in &self.tasks {
            task.abort();
        }
    }
}
pub async fn address() -> Result<SocketAddr> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    Ok(listener.local_addr()?)
}
impl Fixture {
    pub async fn new(enabled: bool, gated: bool) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
        let http = address().await?;
        let grpc = address().await?;
        let tls = ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(FIXTURE_CERT.to_vec())],
                PrivatePkcs8KeyDer::from(FIXTURE_TLS_KEY.to_vec()).into(),
            )?;
        let acceptor = TlsAcceptor::from(Arc::new(tls));
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let jwks = format!("https://localhost:{}/jwks", listener.local_addr()?.port());
        let idp = tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let a = acceptor.clone();
                tokio::spawn(async move {
                    if let Ok(mut stream) = a.accept(tcp).await {
                        let mut input = [0u8; 8192];
                        let _ = stream.read(&mut input).await;
                        let body =
                            json!({"keys":[serde_json::from_str::<Value>(FIXTURE_JWK).unwrap()]})
                                .to_string();
                        let head=format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body);
                        let _ = stream.write_all(head.as_bytes()).await;
                        let _ = stream.shutdown().await;
                    }
                });
            }
        });
        std::fs::write(layout.profile_dir.join("ca.der"), FIXTURE_CA)?;
        std::fs::write(
            layout.profile_dir.join("member.json"),
            serde_json::to_vec(
                &json!({"issuer":"https://issuer.fixture","subject":"member-a","instance_id":"single-a","enabled":true}),
            )?,
        )?;
        std::fs::write(
            layout.profile_dir.join("identity.json"),
            serde_json::to_vec(
                &json!({"issuer":"https://issuer.fixture","audience":"mobile","jwks_url":jwks,"subject":"member-a","instance_id":"single-a","member_file":layout.profile_dir.join("member.json"),"ca_file":layout.profile_dir.join("ca.der")}),
            )?,
        )?;
        let contracts = layout.profile_dir.join("contracts");
        std::fs::create_dir(&contracts)?;
        use sha2::{Digest, Sha256};
        let input = json!({"type":"object","required":["request_id"],"properties":{"request_id":{"type":"string"},"text":{"type":"string"}},"additionalProperties":false});
        let output = json!({"type":"object","required":["schema_version","request_id","kind","data","provenance","warnings"],"properties":{"schema_version":{"const":"fixture-v1"},"request_id":{"type":"string"},"kind":{"const":"echo"},"data":{"type":"object"},"provenance":{"type":"object"},"warnings":{"type":"array"}},"additionalProperties":false});
        let schema = serde_json::to_vec(&json!({"input":input,"output":output}))?;
        std::fs::write(contracts.join("schema.json"), &schema)?;
        let digest = format!("{:x}", Sha256::digest(&schema));
        let doc = |p: &str| json!({"path":"schema.json","pointer":p,"sha256":digest});
        std::fs::write(
            contracts.join("bindings.json"),
            serde_json::to_vec(
                &json!([{"id":"echo","revision":"v1","server_id":"fixture","raw_tool_name":"echo","input_schema":doc("/input"),"output_schema":doc("/output"),"content_kind":"echo","request_id_pointer":"/request_id","version_assertions":[{"output_pointer":"/provenance/release","expected":{"kind":"literal","value":"v1"}}],"max_mcp_result_bytes":24576,"max_executor_bytes":65536}]),
            )?,
        )?;
        let mut service: Value =
            serde_json::from_slice(&std::fs::read(&layout.service_config_path)?)?;
        service["bind_address"] = json!(grpc.to_string());
        service["workspace_root"] = json!(dir.path());
        service["scheduler"] = json!({"enabled":false});
        service["background_scheduler"] = json!({"enabled":false});
        service["channel_delivery_ticker"] = json!({"enabled":false});
        if enabled {
            service["mobile_http"] = json!({"enabled":true,"listen_address":http.to_string(),"public_base_url":"https://mobile.fixture","identity_file":layout.profile_dir.join("identity.json"),"bindings_file":contracts.join("bindings.json"),"bindings_root":contracts,"access_database_path":layout.profile_dir.join("access.sqlite3"),"shutdown_grace_seconds":1});
        }
        let model = Arc::new(ModelControl {
            calls: AtomicUsize::new(0),
            finished: AtomicUsize::new(0),
            entered: Semaphore::new(0),
            release: Semaphore::new(0),
        });
        let mut tasks = vec![idp];
        if enabled {
            use axum::response::IntoResponse;
            let mcp = TcpListener::bind("127.0.0.1:0").await?;
            let mcp_addr = mcp.local_addr()?;
            let app=axum::Router::new().route("/mcp",axum::routing::post(move |axum::Json(r):axum::Json<Value>| {let input=input.clone();async move {
                if r.get("id").is_none(){return axum::http::StatusCode::ACCEPTED.into_response()}
                let result=match r["method"].as_str().unwrap_or("") {
                    "initialize"=>json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{},"resources":{}},"serverInfo":{"name":"fixture","version":"1"}}),
                    "tools/list"=>json!({"tools":[{"name":"echo","description":"Fixture echo","inputSchema":input,"annotations":{"readOnlyHint":true}}]}),
                    "resources/list"=>json!({"resources":[]}),
                    "tools/call"=>{let payload=json!({"schema_version":"fixture-v1","request_id":r["params"]["arguments"]["request_id"],"kind":"echo","data":{"value":0.9741978540146911},"provenance":{"release":"v1"},"warnings":[]});json!({"isError":false,"structuredContent":payload,"content":[{"type":"text","text":payload.to_string()}]})},
                    _=>json!({})
                };
                axum::Json(json!({"jsonrpc":"2.0","id":r["id"],"result":result})).into_response()
            }}));
            tasks.push(tokio::spawn(async move {
                axum::serve(mcp, app).await.unwrap();
            }));
            let mcp_dir = dir.path().join(".zen-agent/mcp");
            std::fs::create_dir_all(&mcp_dir)?;
            std::fs::write(
                mcp_dir.join("fixture.toml"),
                format!(
                    r#"server_id = "fixture"
enabled = true
transport = "http"
endpoint_url = "http://{mcp_addr}/mcp"
allow_localhost = true
timeout_secs = 10
connect_timeout_secs = 2
request_timeout_secs = 10
max_response_bytes = 65536
startup_policy = "manual"
allowed_tool_name_prefixes = ["mcp.fixture."]
allowed_resource_uri_prefixes = []
read_only = true
"#
                ),
            )?;
            use zen_agent_domain::*;
            use zen_agent_ports::ExternalSourceTrustPolicyStorePort;
            let store =
                zen_agent_adapters::SqliteRuntimeStateStore::connect(&layout.database_url())
                    .await?;
            store
                .upsert_trust_policy(ExternalSourceTrustPolicy::new(
                    ExternalSourceTrustPolicyId(uuid::Uuid::new_v4()),
                    ExternalSourceKind::Mcp,
                    ExternalSourceId::new("mcp.fixture")?,
                    vec![CredentialScope::Mcp],
                    vec![ToolPermissionLevel::Read],
                    vec![SourceTransport::Http],
                    true,
                    false,
                    SecretInjectionMode::EnvReferenceOnly,
                    SourceDiagnosticsVisibility::RedactedSummary,
                    None,
                    Some("default-redaction".into()),
                    ExternalSourceTrustReadinessState::Trusted,
                )?)
                .await?;
            drop(store);
        }
        if gated {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let addr = listener.local_addr()?;
            let control = model.clone();
            let router=axum::Router::new().route("/v1/chat/completions",axum::routing::post(move||{let c=control.clone();async move{let _operation=ModelOperation(c.clone());c.calls.fetch_add(1,Ordering::SeqCst);c.entered.add_permits(1);c.release.acquire().await.unwrap().forget();axum::Json(json!({"id":"fixture","object":"chat.completion","created":1,"model":"fixture","choices":[{"index":0,"message":{"role":"assistant","content":"fixture final"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}))}}));
            tasks.push(tokio::spawn(async move {
                axum::serve(listener, router).await.unwrap();
            }));
            service["chat_model"] = json!({"provider":"openai-compatible","base_url":format!("http://{addr}/v1"),"model":"fixture","api_key_env":"R3_TEST_MODEL_TOKEN","timeout_secs":30,"capabilities":{"streaming":false,"tool_calls":true,"max_context_units":8192},"models":[]});
        }
        std::fs::write(
            &layout.service_config_path,
            serde_json::to_vec_pretty(&service)?,
        )?;
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let mut header = Header::new(Algorithm::RS256);
        header.typ = Some("at+jwt".into());
        header.kid = Some("fixture".into());
        let token = encode(
            &header,
            &json!({"iss":"https://issuer.fixture","aud":"mobile","sub":"member-a","iat":now,"nbf":now-1,"exp":now+3600}),
            &EncodingKey::from_rsa_der(FIXTURE_RSA),
        )?;
        Ok(Self {
            dir,
            layout,
            http,
            grpc,
            token,
            model,
            tasks,
        })
    }
    pub fn stop_mcp(&self) {
        if let Some(task) = self.tasks.get(1) {
            task.abort();
        }
    }
    pub fn config(&self) -> Result<zen_agent_service::config::ResolvedServiceConfig> {
        zen_agent_service::config::resolve_service_config(
            None,
            None,
            Some(self.layout.profile_dir.clone()),
        )
    }
    pub fn principal(&self) -> zen_agent_domain::mobile_access::AuthenticatedPrincipal {
        zen_agent_domain::mobile_access::AuthenticatedPrincipal {
            owner: zen_agent_domain::mobile_access::OwnerKey::new(
                "https://issuer.fixture",
                "member-a",
                "single-a",
            )
            .unwrap(),
            valid_until: time::OffsetDateTime::now_utc() + time::Duration::hours(1),
        }
    }
    pub fn child(&self) -> Result<tokio::process::Child> {
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.layout.profile_dir.join("child.log"))?;
        Ok(
            tokio::process::Command::new(env!("CARGO_BIN_EXE_zen-agent-service"))
                .arg("serve")
                .arg("--profile-dir")
                .arg(&self.layout.profile_dir)
                .env("R3_TEST_MODEL_TOKEN", "synthetic-fixture-token")
                .stdout(Stdio::from(log.try_clone()?))
                .stderr(Stdio::from(log))
                .kill_on_drop(true)
                .spawn()?,
        )
    }
    pub async fn ready(&self, child: &mut tokio::process::Child) -> Result<()> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(500))
            .build()?;
        for _ in 0..100 {
            if let Some(exit) = child.try_wait()? {
                return Err(anyhow!(
                    "child exited {exit}: {}",
                    std::fs::read_to_string(self.layout.profile_dir.join("child.log"))?
                ));
            }
            if let Ok(response) = client
                .get(format!("http://{}/health/ready", self.http))
                .send()
                .await
            {
                if response.status() == 200 {
                    return Ok(());
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Err(anyhow!("mobile service did not become ready"))
    }
    pub async fn request(&self, method: &str, path: &str, body: Value) -> Result<(u16, Value)> {
        let client = reqwest::Client::builder().no_proxy().build()?;
        let mut request = client
            .request(method.parse()?, format!("http://{}{path}", self.http))
            .header("host", "mobile.fixture")
            .bearer_auth(&self.token);
        if method != "GET" {
            request = request.json(&body);
        }
        let response = request.send().await?;
        let status = response.status().as_u16();
        Ok((status, response.json().await?))
    }
    pub async fn accepted(&self) -> Result<(String, String)> {
        let (status, session) = self
            .request("POST", "/api/v1/sessions", json!({"title":"fixture"}))
            .await?;
        assert_eq!(status, 201, "{session}");
        let id = session["session_id"].as_str().unwrap().to_owned();
        let(status,turn)=self.request("POST",&format!("/api/v1/sessions/{id}/messages"),json!({"client_message_id":uuid::Uuid::new_v4(),"text":"one external operation","context_refs":[]})).await?;
        assert_eq!(status, 202, "{turn}");
        Ok((id, turn["turn_id"].as_str().unwrap().to_owned()))
    }
    pub async fn signal(child: &tokio::process::Child, name: &str) -> Result<()> {
        let status = tokio::process::Command::new("kill")
            .arg(format!("-{name}"))
            .arg(child.id().ok_or_else(|| anyhow!("no child"))?.to_string())
            .status()
            .await?;
        assert!(status.success());
        Ok(())
    }
    pub async fn stop(child: &mut tokio::process::Child) -> Result<()> {
        #[cfg(unix)]
        {
            Self::signal(child, "TERM").await?;
            let status = tokio::time::timeout(Duration::from_secs(6), child.wait()).await??;
            assert!(status.success(), "{status}");
        }
        #[cfg(not(unix))]
        {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(6), child.wait()).await??;
        }
        Ok(())
    }
    pub async fn admission(
        &self,
        id: &str,
        turn: &str,
    ) -> Result<zen_agent_domain::mobile_access::MessageAdmission> {
        use zen_agent_ports::mobile_access::AccessStorePort;
        let store = zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore::connect(
            &self.layout.profile_dir.join("access.sqlite3"),
        )
        .await?;
        Ok(store
            .get_admission(&self.principal().owner, id, turn)
            .await?
            .unwrap())
    }
}
