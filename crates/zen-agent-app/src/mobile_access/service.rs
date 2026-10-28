//! Generic authenticated use cases over the single existing runtime.
use super::{identity::AccessIdentity, storage::canonical_tool_input_digest};
use crate::ZenAgentApp;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::mobile_access::*;
use zen_agent_ports::mobile_access::*;
pub const MAX_HTTP_BYTES: usize = 65536;
#[derive(Clone)]
pub struct MobileAccessConfig {
    pub workspace_id: String,
    pub workspace_root: PathBuf,
    pub public_base_url: String,
}
type CallKey = (OwnerKey, String, String);
struct ClaimGuard {
    keys: Arc<Mutex<HashSet<CallKey>>>,
    key: CallKey,
}
impl Drop for ClaimGuard {
    fn drop(&mut self) {
        if let Ok(mut keys) = self.keys.lock() {
            keys.remove(&self.key);
        }
    }
}
pub struct MobileAccessService {
    pub(crate) config: MobileAccessConfig,
    pub(crate) identity: Arc<AccessIdentity>,
    pub(crate) bindings: Arc<dyn BindingRegistryPort>,
    pub(crate) admission: Arc<dyn ResultAdmissionPort>,
    pub(crate) store: Arc<dyn AccessStorePort>,
    pub(crate) app: ZenAgentApp,
    pub(crate) dispatch: Arc<dyn ReadonlyToolDispatchPort>,
    calls: Arc<Mutex<HashSet<CallKey>>>,
    authority: String,
    origin: String,
    remote_sessions: super::sessions::RemoteSessionService,
    output_service: Option<Arc<super::outputs::RemoteOutputService>>,
    document_service: Option<Arc<crate::document_delivery::service::DocumentDeliveryService>>,
    events: super::events::RemoteEventHub,
}
impl MobileAccessService {
    pub fn new(
        mut config: MobileAccessConfig,
        identity: Arc<AccessIdentity>,
        bindings: Arc<dyn BindingRegistryPort>,
        admission: Arc<dyn ResultAdmissionPort>,
        store: Arc<dyn AccessStorePort>,
        app: ZenAgentApp,
    ) -> AccessResult<Self> {
        let invalid = || AccessError::new("invalid_mobile_config", 503, false);
        if config.workspace_id.trim().is_empty()
            || config.workspace_id.len() > 128
            || app.tool_execution_gate().is_none()
        {
            return Err(invalid());
        }
        config.workspace_root =
            std::fs::canonicalize(&config.workspace_root).map_err(|_| invalid())?;
        let url = url::Url::parse(&config.public_base_url).map_err(|_| invalid())?;
        if url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
        {
            return Err(invalid());
        }
        let authority =
            url[url::Position::BeforeHost..url::Position::AfterPort].to_ascii_lowercase();
        let origin = url.origin().ascii_serialization();
        let dispatch = Arc::new(app.readonly_tools());
        let remote_sessions = super::sessions::RemoteSessionService::new(
            config.clone(),
            identity.clone(),
            store.clone(),
            app.clone(),
        );
        let events = super::events::RemoteEventHub::new(remote_sessions.clone(), bindings.clone());
        Ok(Self {
            events,
            config,
            identity,
            bindings,
            admission,
            store,
            app,
            dispatch,
            calls: Arc::new(Mutex::new(HashSet::new())),
            authority,
            origin,
            remote_sessions,
            output_service: None,
            document_service: None,
        })
    }
    pub fn with_outputs(mut self, outputs: Arc<super::outputs::RemoteOutputService>) -> Self {
        self.output_service = Some(outputs);
        self
    }
    pub fn with_documents(
        mut self,
        service: Arc<crate::document_delivery::service::DocumentDeliveryService>,
    ) -> Self {
        self.document_service = Some(service);
        self
    }
    pub fn documents(
        &self,
    ) -> AccessResult<&crate::document_delivery::service::DocumentDeliveryService> {
        self.document_service
            .as_deref()
            .ok_or_else(|| AccessError::new("setup_needed", 503, false))
    }
    pub fn outputs(&self) -> AccessResult<&super::outputs::RemoteOutputService> {
        self.output_service
            .as_deref()
            .ok_or_else(|| AccessError::new("outputs_not_configured", 503, false))
    }
    pub fn events(&self) -> &super::events::RemoteEventHub {
        &self.events
    }
    pub fn remote_sessions(&self) -> &super::sessions::RemoteSessionService {
        &self.remote_sessions
    }
    pub fn runtime(&self) -> &ZenAgentApp {
        &self.app
    }
    pub fn expected_authority(&self) -> &str {
        &self.authority
    }
    pub fn public_origin(&self) -> &str {
        &self.origin
    }
    pub fn inflight_tool_calls(&self) -> usize {
        self.calls.lock().map(|s| s.len()).unwrap_or(usize::MAX)
    }
    pub async fn authenticate(&self, headers: &[&str]) -> AccessResult<AuthenticatedPrincipal> {
        let bearer = zen_agent_adapters::mobile_access::oidc::extract_bearer(headers)?;
        self.identity.authenticate(bearer).await
    }
    pub async fn me(&self, p: &AuthenticatedPrincipal) -> AccessResult<Value> {
        self.identity.check(p).await?;
        Ok(
            json!({"schema_version":"mobile-api-v1","subject":p.owner.subject(),"instance_id":p.owner.instance_id(),"expires_at":timestamp(p.valid_until)?}),
        )
    }
    pub async fn capabilities(&self, p: &AuthenticatedPrincipal) -> AccessResult<Value> {
        self.identity.check(p).await?;
        let document_delivery = self
            .document_service
            .as_ref()
            .map(|s| s.capability())
            .unwrap_or_else(|| json!({"status":"disabled"}));
        Ok(
            json!({"document_delivery":document_delivery,"output_presets":self.output_service.as_ref().map(|s|s.presets()).unwrap_or_else(||json!([])),"schema_version":"mobile-api-v1","budgets":{"max_request_bytes":65536,"max_result_bytes":65536,"tool_concurrency":2,"execution_timeout_seconds":15},"receipt_retention_seconds":86400,"idempotency_retention_seconds":604800,"events_replay":false}),
        )
    }
    pub async fn tool_bindings(&self, p: &AuthenticatedPrincipal) -> AccessResult<Value> {
        self.identity.check(p).await?;
        let mut items = Vec::new();
        for b in self.bindings.list()? {
            let (input, output) = self.bindings.schemas(&b.id)?;
            let input = schema_object(input);
            let output = schema_object(output);
            items.push(json!({"id":b.id,"revision":b.revision,"content_kind":b.content_kind,"input_schema":input,"output_schema":output}));
        }
        Ok(json!({"schema_version":"mobile-api-v1","items":items}))
    }
    pub async fn call_tool(
        &self,
        p: &AuthenticatedPrincipal,
        mut c: ToolCallCommand,
    ) -> AccessResult<Value> {
        self.identity.check(p).await?;
        if c.request_id.is_empty()
            || c.request_id.chars().count() > 128
            || c.tool_binding_id.is_empty()
            || c.tool_binding_id.chars().count() > 128
            || !c.arguments.is_object()
        {
            return Err(AccessError::invalid_input());
        }
        let b = self
            .bindings
            .get(&c.tool_binding_id)?
            .ok_or_else(|| AccessError::new("tool_not_allowed", 403, false))?;
        inject_request_id(&mut c.arguments, &b.request_id_pointer, &c.request_id)?;
        self.admission.validate_input(&b, &c.arguments)?;
        let digest = canonical_tool_input_digest(&b, &c.arguments)?;
        if let Some(r) = self
            .store
            .find_receipt(
                &p.owner,
                &b.id,
                &c.request_id,
                &digest,
                OffsetDateTime::now_utc(),
            )
            .await?
        {
            return receipt_view(&r);
        }
        let key = (p.owner.clone(), b.id.clone(), c.request_id.clone());
        {
            let mut keys = self.calls.lock().map_err(|_| AccessError::unavailable())?;
            if !keys.insert(key.clone()) {
                return Err(AccessError::conflict());
            }
        }
        let _claim = ClaimGuard {
            keys: self.calls.clone(),
            key,
        };
        let ingress = TrustedReadonlyIngress::remote_http(
            p.owner.clone(),
            self.config.workspace_id.clone(),
            Uuid::new_v4().to_string(),
            self.config.workspace_root.clone(),
        );
        let executing = self.dispatch.execute(&b, c.arguments.clone(), ingress);
        tokio::pin!(executing);
        let deadline = tokio::time::sleep(std::time::Duration::from_secs(15));
        tokio::pin!(deadline);
        let mut recheck = tokio::time::interval_at(
            tokio::time::Instant::now() + std::time::Duration::from_secs(1),
            std::time::Duration::from_secs(1),
        );
        recheck.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let executed = loop {
            tokio::select! {
                result=&mut executing => break result?,
                _=&mut deadline => return Err(AccessError::new("execution_timeout",504,true)),
                _=recheck.tick() => self.identity.check(p).await?,
            }
        };
        self.identity.check(p).await?;
        let verified = self.admission.admit(&b, &c.arguments, &executed)?;
        let now = OffsetDateTime::now_utc();
        let preview = Receipt {
            id: Uuid::nil().to_string(),
            owner: p.owner.clone(),
            binding_id: b.id.clone(),
            kind: b.content_kind.clone(),
            request_id: c.request_id.clone(),
            input_digest: digest.clone(),
            result: verified.clone(),
            created_at: now,
            expires_at: now + Duration::hours(24),
        };
        // Reserve maximum RFC3339 fractional timestamp variation before the commit.
        if receipt_view(&preview)?.to_string().len() > MAX_HTTP_BYTES - 64 {
            return Err(AccessError::new("result_too_large", 413, false));
        }
        let receipt = self
            .store
            .commit_receipt(&p.owner, &b, &c.request_id, &digest, &verified)
            .await?;
        let response = receipt_view(&receipt)?;
        if response.to_string().len() > MAX_HTTP_BYTES {
            return Err(AccessError::new("result_too_large", 413, false));
        }
        Ok(response)
    }
    pub async fn get_receipt(&self, p: &AuthenticatedPrincipal, id: &str) -> AccessResult<Value> {
        self.identity.check(p).await?;
        let r = self
            .store
            .get_receipt(&p.owner, id, OffsetDateTime::now_utc())
            .await?
            .ok_or_else(AccessError::not_found)?;
        receipt_view(&r)
    }
    pub async fn save_artifact(
        &self,
        p: &AuthenticatedPrincipal,
        c: &SaveArtifactCommand,
    ) -> AccessResult<ArtifactSaveOutcome> {
        self.identity.check(p).await?;
        if c.title.as_ref().is_some_and(|t| t.chars().count() > 128) {
            return Err(AccessError::invalid_input());
        }
        self.store
            .save_artifact(
                &p.owner,
                &c.source_result_id,
                c.title.as_deref(),
                OffsetDateTime::now_utc(),
            )
            .await
    }
    pub async fn get_artifact(&self, p: &AuthenticatedPrincipal, id: &str) -> AccessResult<Value> {
        self.identity.check(p).await?;
        artifact_view(
            &self
                .store
                .get_artifact(&p.owner, id)
                .await?
                .ok_or_else(AccessError::not_found)?,
        )
    }
    pub async fn list_artifacts(
        &self,
        p: &AuthenticatedPrincipal,
        q: &PageQuery,
    ) -> AccessResult<Value> {
        self.identity.check(p).await?;
        let page = self.store.list_artifacts(&p.owner, q).await?;
        let items = page
            .items
            .iter()
            .map(artifact_view)
            .collect::<AccessResult<Vec<_>>>()?;
        Ok(json!({"schema_version":"mobile-api-v1","items":items,"next_cursor":page.next_cursor}))
    }
}
// JSON Schema accepts boolean roots, while the public discovery DTO uses objects.
// allOf preserves both boolean schemas without changing their validation meaning.
fn schema_object(schema: Value) -> Value {
    if schema.is_boolean() {
        json!({"allOf": [schema]})
    } else {
        schema
    }
}
pub fn timestamp(time: OffsetDateTime) -> AccessResult<String> {
    time.to_offset(time::UtcOffset::UTC)
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|_| AccessError::invalid_result())
}
fn inject_request_id(args: &mut Value, pointer: &str, id: &str) -> AccessResult<()> {
    if let Some(old) = args.pointer(pointer) {
        return if old.as_str() == Some(id) {
            Ok(())
        } else {
            Err(AccessError::invalid_input())
        };
    }
    let (parent, last) = pointer
        .rsplit_once('/')
        .ok_or_else(AccessError::invalid_input)?;
    let key = last.replace("~1", "/").replace("~0", "~");
    let object = args
        .pointer_mut(parent)
        .and_then(Value::as_object_mut)
        .ok_or_else(AccessError::invalid_input)?;
    object.insert(key, Value::String(id.into()));
    Ok(())
}
pub fn receipt_view(r: &Receipt) -> AccessResult<Value> {
    let p = &r.result.payload;
    let envelope = p.as_object().is_some_and(|o| {
        o.keys().all(|k| {
            matches!(
                k.as_str(),
                "schema_version" | "request_id" | "kind" | "data" | "provenance" | "warnings"
            )
        })
    }) && p["data"].is_object()
        && p["provenance"].is_object()
        && p["warnings"].as_array().is_some_and(|a| {
            a.iter().all(|v| {
                v.as_str()
                    .is_some_and(|s| !s.is_empty() && s.chars().count() <= 1024)
            })
        });
    let (data, provenance, warnings) = if envelope {
        (
            p["data"].clone(),
            p["provenance"].clone(),
            p["warnings"].clone(),
        )
    } else {
        (
            p.clone(),
            json!({"binding_revision":r.result.binding_revision,"schema_digest":r.result.schema_digest}),
            json!([]),
        )
    };
    Ok(
        json!({"schema_version":"mobile-api-v1","receipt_schema_version":"result-receipt-v1","result_id":r.id,"tool_binding_id":r.binding_id,"request_id":r.request_id,"kind":r.kind,"data":data,"provenance":provenance,"warnings":warnings,"created_at":timestamp(r.created_at)?,"expires_at":timestamp(r.expires_at)?}),
    )
}
pub fn artifact_view(a: &Artifact) -> AccessResult<Value> {
    Ok(
        json!({"schema_version":"snapshot-v1","artifact_id":a.id,"source_result_id":a.source_result_id,"tool_binding_id":a.binding_id,"title":a.title,"input_digest":a.input_digest,"payload":a.content.payload,"created_at":timestamp(a.created_at)?}),
    )
}
