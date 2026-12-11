//! Authentication at the outermost HTTP/gRPC boundary; legacy data stays closed until scoped.
use crate::config::ResolvedServiceConfig;
use anyhow::{ensure, Result};
use zen_agent_core::AuthMode;
pub fn team_mode(config: &ResolvedServiceConfig) -> Result<bool> {
    let auth = config
        .auth
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("auth.mode must be explicitly configured"))?;
    ensure!(
        config.bind_address.ip().is_loopback(),
        "service requires protected loopback transport"
    );
    match auth.mode {
        AuthMode::TeamEnforced => Ok(true),
        AuthMode::LocalDevSingleUser => {
            ensure!(config.feishu.is_none(), "Feishu requires team_enforced");
            Ok(false)
        }
    }
}

use axum::{
    extract::{Request, State},
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};
use tower::{Layer, Service};
use zen_agent_adapters::{team_iam::feishu::FeishuIdentityProvider, SqliteRuntimeStateStore};
use zen_agent_app::team_auth::{LoginPoll, TeamAuthService};
use zen_agent_domain::{ActorContext, ExecutionOrigin};
use zen_agent_ports::IdentityProviderPort;
use zen_agent_proto::control::*;

const HEALTH: &str = "/zenagent.control.v1.HealthControl/Check";
const START: &str = "/zenagent.control.v1.TeamAuthControl/StartDeviceLogin";
const POLL: &str = "/zenagent.control.v1.TeamAuthControl/PollDeviceLogin";
const WHO: &str = "/zenagent.control.v1.TeamAuthControl/WhoAmI";
const REVOKE: &str = "/zenagent.control.v1.TeamAuthControl/RevokeCurrentToken";
const BRIDGE: &str = "/zenagent.control.v1.ChannelControl/ForwardFeishuCallback";
const BRIDGE_ROUTES: &[&str] = &[
    BRIDGE,
    "/zenagent.control.v1.ChannelControl/SubmitIngress",
    "/zenagent.control.v1.ChannelControl/SubmitChannelIngress",
];
const COOKIE: &str = zen_agent_http::team::TEAM_LOGIN_COOKIE;
const SESSION_COOKIE: &str = zen_agent_http::team::TEAM_SESSION_COOKIE;
const WEB_CSRF_HEADER: &str = zen_agent_http::team::TEAM_WEB_CSRF_HEADER;

/// Only a hash is retained by long-lived responses; never the bearer secret.
#[derive(Clone)]
pub(crate) struct TeamTokenHash(pub(crate) String);
impl TeamTokenHash {
    pub(crate) async fn require_current(
        &self,
        store: &SqliteRuntimeStateStore,
        actor: &zen_agent_domain::ActorContext,
    ) -> Result<()> {
        use zen_agent_ports::TeamLoginStorePort;
        ensure!(
            store
                .token_user(&self.0, time::OffsetDateTime::now_utc().unix_timestamp())
                .await?
                == Some(actor.user_id()),
            "team.auth.token_revoked"
        );
        Ok(())
    }
}

#[derive(Clone)]
pub struct TeamIngress {
    pub(crate) governance_app: Option<zen_agent_app::ZenAgentApp>,
    pub(crate) team_audit: Option<Arc<SqliteRuntimeStateStore>>,
    auth: Option<Arc<TeamAuthService>>,
    data_ready: Arc<std::sync::atomic::AtomicBool>,
    execution_probe: Arc<tokio::sync::Mutex<Option<(std::time::Instant, bool)>>>,
    verification_uri: String,
    authority: String,
    origin: String,
    grpc_authority: String,
    bridge_ref: Option<String>,
    pub(crate) workspace_files: Option<Arc<zen_agent_app::workspace::WorkspaceService>>,
    pub(crate) active_prompt_tasks: Arc<
        tokio::sync::Mutex<
            std::collections::HashMap<
                uuid::Uuid,
                std::collections::HashMap<String, tokio::task::AbortHandle>,
            >,
        >,
    >,
    pub(crate) shutdown_token: tokio_util::sync::CancellationToken,
    pub(crate) provider_state: Option<crate::grpc::SwitchableChatModel>,
    rate_limiter: zen_agent_http::team::TeamRateLimiter,
    resources: Option<(
        Arc<SqliteRuntimeStateStore>,
        Arc<zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore>,
    )>,
}
impl TeamIngress {
    pub fn with_governance_app(mut self, app: zen_agent_app::ZenAgentApp) -> Self {
        self.governance_app = Some(app);
        self
    }
    pub fn with_provider_state(mut self, state: crate::grpc::SwitchableChatModel) -> Self {
        self.provider_state = Some(state);
        self
    }
    pub fn with_shutdown_token(mut self, token: tokio_util::sync::CancellationToken) -> Self {
        self.shutdown_token = token;
        self
    }
    pub fn new(
        auth: Arc<TeamAuthService>,
        public_origin: &str,
        bridge_ref: Option<String>,
    ) -> Result<Self> {
        let origin = zen_agent_core::validate_public_origin(public_origin)
            .map_err(|_| anyhow::anyhow!("team.auth.invalid_origin"))?;
        let url = url::Url::parse(&origin)?;
        let authority = url[url::Position::BeforeHost..url::Position::AfterPort].to_owned();
        Ok(Self {
            governance_app: None,
            team_audit: None,
            auth: Some(auth),
            data_ready: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            execution_probe: Default::default(),
            verification_uri: format!("{origin}/auth/device"),
            authority,
            origin,
            grpc_authority: String::new(),
            bridge_ref,
            resources: None,
            workspace_files: None,
            active_prompt_tasks: Default::default(),
            shutdown_token: tokio_util::sync::CancellationToken::new(),
            provider_state: None,
            rate_limiter: zen_agent_http::team::TeamRateLimiter::new(),
        })
    }
    pub fn with_resources(
        mut self,
        runtime: Arc<SqliteRuntimeStateStore>,
        access: Arc<zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore>,
    ) -> Self {
        self.team_audit = Some(runtime.clone());
        self.resources = Some((runtime, access));
        self
    }
    pub fn with_workspace_files(
        mut self,
        runtime: Arc<SqliteRuntimeStateStore>,
        root: std::path::PathBuf,
    ) -> Result<Self> {
        self = self.with_workspace_file_limits(
            runtime,
            root,
            zen_agent_domain::WorkspaceFileLimits::default(),
        )?;
        Ok(self)
    }
    pub fn with_workspace_file_limits(
        mut self,
        runtime: Arc<SqliteRuntimeStateStore>,
        root: std::path::PathBuf,
        limits: zen_agent_domain::WorkspaceFileLimits,
    ) -> Result<Self> {
        let repositories = Arc::new(zen_agent_app::repository::RepositoryService::new(
            runtime.clone(),
            Arc::new(zen_agent_adapters::RepositorySecrets::new(
                crate::secret_backend::build_for_profile_dir(&root)?,
            )),
            crate::repository::origins_from_env()?,
        )?);
        self.team_audit = Some(runtime.clone());
        self.workspace_files = Some(Arc::new(
            zen_agent_app::workspace::WorkspaceService::new(runtime, root)?
                .with_file_limits(limits)?
                .with_repositories(repositories),
        ));
        Ok(self)
    }
    pub fn with_session_containers(
        mut self,
        containers: Arc<dyn zen_agent_ports::SessionContainerPort>,
    ) -> Result<Self> {
        let files = self
            .workspace_files
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("workspace.not_configured"))?;
        self.workspace_files = Some(Arc::new(
            files.as_ref().clone().with_session_containers(containers),
        ));
        Ok(self)
    }
    /// Shared login construction, without any business Runtime or data gate bypass.
    pub async fn authentication_only(
        feishu: Option<&zen_agent_core::FeishuProfileConfig>,
        store: Arc<SqliteRuntimeStateStore>,
        bridge_ref: Option<String>,
    ) -> Result<Self> {
        Self::authentication_only_with_origin(feishu, None, store, bridge_ref).await
    }

    pub async fn authentication_only_with_origin(
        feishu: Option<&zen_agent_core::FeishuProfileConfig>,
        public_origin: Option<&str>,
        store: Arc<SqliteRuntimeStateStore>,
        bridge_ref: Option<String>,
    ) -> Result<Self> {
        let mut provider: Option<Arc<dyn IdentityProviderPort>> = None;
        let configured_origin = public_origin
            .map(zen_agent_core::validate_public_origin)
            .transpose()?;
        let mut origin = configured_origin
            .clone()
            .unwrap_or_else(|| "https://localhost".to_owned());
        if let Some(feishu) = feishu {
            feishu.validate()?;
            if let Some(login) = &feishu.login {
                let url = url::Url::parse(&login.redirect_uri)?;
                ensure!(
                    url.path() == "/auth/feishu/callback",
                    "feishu.login.redirect_uri must end in /auth/feishu/callback"
                );
                let feishu_origin = url.origin().ascii_serialization();
                if let Some(expected) = configured_origin.as_deref() {
                    ensure!(
                        feishu_origin == expected,
                        "auth.public_origin must match feishu.login.redirect_uri origin"
                    );
                } else {
                    origin = feishu_origin;
                }
                let secret = crate::config::resolve_feishu_secret(&feishu.app_secret_ref)?;
                provider = Some(Arc::new(FeishuIdentityProvider::new(
                    &feishu.app_id,
                    &feishu.tenant_key,
                    &secret,
                    &login.redirect_uri,
                )?));
            }
        }
        let auth = Arc::new(TeamAuthService::new(store.clone(), store.clone(), provider).await?);
        let mut ingress = Self::new(auth, &origin, bridge_ref)?;
        ingress.team_audit = Some(store);
        Ok(ingress)
    }
    pub async fn from_config(
        config: &ResolvedServiceConfig,
        store: SqliteRuntimeStateStore,
    ) -> Result<Self> {
        if !team_mode(config)? {
            return Ok(Self {
                governance_app: None,
                team_audit: None,
                auth: None,
                data_ready: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                execution_probe: Default::default(),
                verification_uri: String::new(),
                authority: String::new(),
                origin: String::new(),
                grpc_authority: String::new(),
                bridge_ref: None,
                resources: None,
                workspace_files: None,
                active_prompt_tasks: Default::default(),
                shutdown_token: tokio_util::sync::CancellationToken::new(),
                provider_state: None,
                rate_limiter: zen_agent_http::team::TeamRateLimiter::new(),
            });
        }
        crate::inspect_team_open_gate(&config.database_url)
            .await?
            .require_ready()?;
        let store = Arc::new(store);
        let mut ingress = Self::authentication_only_with_origin(
            config.feishu.as_ref(),
            config
                .auth
                .as_ref()
                .and_then(|a| a.public_origin.as_deref()),
            store.clone(),
            config
                .auth
                .as_ref()
                .map(|a| a.channel_bridge_secret_ref.clone())
                .filter(|s| !s.is_empty()),
        )
        .await?;
        ingress = ingress.with_workspace_file_limits(
            store.clone(),
            config.workspace_root.clone(),
            crate::workspace_files::limits_from_env()?,
        )?;
        // Team production always uses Session containers; missing Docker fails closed.
        {
            let docker = config
                .sandbox
                .as_ref()
                .filter(|s| s.enabled)
                .and_then(|s| s.docker.clone())
                .filter(|d| d.enabled)
                .ok_or_else(|| anyhow::anyhow!("session.container_not_configured"))?;
            let root = config.profile_dir.join("sandbox-runtime");
            if !root.exists() {
                std::fs::create_dir(&root)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700))?;
                }
            }
            let policy = zen_agent_adapters::inspect_docker_service_root_policy(&root)?;
            let containers = zen_agent_adapters::DockerSessionContainers::new(
                docker.clone(),
                policy.clone(),
                Arc::new(zen_agent_adapters::ProcessDockerCliTransport),
            )?;
            ingress = ingress.with_session_containers(Arc::new(containers))?;
            let origins = crate::repository::origins_from_env()?;
            let transfer = zen_agent_adapters::repository_transfer::DockerRepositoryTransfers::new(
                docker,
                policy,
                Arc::new(zen_agent_adapters::ProcessDockerCliTransport),
                zen_agent_adapters::RepositoryRemotePolicy::new(origins.clone())?,
                std::env::var_os("ZEN_AGENT_REPOSITORY_CA_FILE").map(std::path::PathBuf::from),
            )?;
            let repositories = Arc::new(
                zen_agent_app::repository::RepositoryService::new(
                    store.clone(),
                    Arc::new(zen_agent_adapters::RepositorySecrets::new(
                        crate::secret_backend::build_for_profile_dir(&config.profile_dir)?,
                    )),
                    origins,
                )?
                .with_transfer(Arc::new(transfer)),
            );
            ingress.workspace_files = Some(Arc::new(
                ingress
                    .workspace_files
                    .as_ref()
                    .expect("workspace files configured")
                    .as_ref()
                    .clone()
                    .with_repositories(repositories),
            ));
        }
        let files = ingress
            .workspace_files
            .as_ref()
            .expect("workspace files configured");
        files.recover_file_storage().await?;
        if let Some(mobile) = &config.mobile_http {
            // Only the retained database path is used: never load identity/member/binding files.
            if mobile.access_database_path.is_file() {
                let access = Arc::new(
                    zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore::connect(
                        &mobile.access_database_path,
                    )
                    .await?,
                );
                access.backfill_team_ownership(&store).await?;
                use zen_agent_ports::TeamIdentityStorePort;
                for user in store.list_users().await? {
                    if user.enabled && user.user_id != zen_agent_domain::UserId::local_single_user()
                    {
                        files
                            .migrate_legacy_files(
                                &ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp),
                                &access,
                            )
                            .await?;
                    }
                }
                ingress.resources = Some((store, access));
            }
        }
        ingress.set_data_ready(true);
        Ok(ingress)
    }
    pub fn is_data_ready(&self) -> bool {
        self.data_ready.load(std::sync::atomic::Ordering::Acquire)
    }
    pub fn set_data_ready(&self, ready: bool) {
        self.data_ready
            .store(ready, std::sync::atomic::Ordering::Release);
    }
    async fn execution_available(&self) -> bool {
        let Some(workspaces) = self
            .workspace_files
            .as_ref()
            .filter(|_| self.is_data_ready())
        else {
            return false;
        };
        let refresh_interval = std::time::Duration::from_secs(5);
        let mut cached = self.execution_probe.lock().await;
        if let Some((checked_at, available)) = *cached {
            if checked_at.elapsed() < refresh_interval {
                return available;
            }
        }
        let available =
            tokio::time::timeout(refresh_interval, workspaces.check_execution_backend())
                .await
                .is_ok_and(|result| result.is_ok());
        *cached = Some((std::time::Instant::now(), available));
        available
    }

    pub fn with_grpc_authority(mut self, authority: String) -> Self {
        self.grpc_authority = authority;
        self
    }
    /// Production startup admits scoped business routes only after the ownership gate.
    pub fn team_enforced(&self) -> bool {
        self.auth.is_some()
    }
    pub(crate) fn auth(&self) -> Option<&Arc<TeamAuthService>> {
        self.auth.as_ref()
    }
    pub fn origin(&self) -> &str {
        &self.origin
    }
    async fn grpc_authorize(
        &self,
        headers: &HeaderMap,
        uri: &http::Uri,
    ) -> std::result::Result<Option<ActorContext>, tonic::Status> {
        let Some(auth) = &self.auth else {
            return Ok(None);
        };
        let permitted = |host: &str| {
            host.eq_ignore_ascii_case(&self.grpc_authority)
                || host.eq_ignore_ascii_case(&self.authority)
        };
        let hosts = headers.get_all("host").iter().collect::<Vec<_>>();
        if hosts.len() > 1
            || hosts
                .first()
                .is_some_and(|h| !h.to_str().is_ok_and(permitted))
            || uri.authority().is_some_and(|a| !permitted(a.as_str()))
            || headers.contains_key("origin")
            || uri.query().is_some()
        {
            return Err(tonic::Status::permission_denied("request_not_permitted"));
        }
        let path = uri.path();
        if [HEALTH, START, POLL].contains(&path) {
            return Ok(None);
        }
        if path == BRIDGE
            || (BRIDGE_ROUTES.contains(&path) && headers.contains_key("x-zen-channel-bridge"))
        {
            let reference = self
                .bridge_ref
                .as_ref()
                .ok_or_else(|| tonic::Status::unauthenticated("bridge_not_configured"))?;
            let expected = crate::config::resolve_feishu_secret(reference)
                .map_err(|_| tonic::Status::unauthenticated("invalid_bridge"))?;
            if headers.get_all("x-zen-channel-bridge").iter().count() != 1 {
                return Err(tonic::Status::unauthenticated("invalid_bridge"));
            }
            let metadata = tonic::metadata::MetadataMap::from_headers(headers.clone());
            crate::feishu_callback_bridge::authorize_channel_bridge(&metadata, &expected)?;
            return Ok(None);
        }
        let token =
            bearer(headers).ok_or_else(|| tonic::Status::unauthenticated("invalid_token"))?;
        let actor = auth
            .authenticate(token, ExecutionOrigin::RemoteHttp)
            .await
            .map_err(|_| tonic::Status::unauthenticated("invalid_token"))?;
        let scoped = matches!(
            path,
            "/zenagent.control.v1.SessionControl/StartSession"
                | "/zenagent.control.v1.SessionControl/GetSession"
                | "/zenagent.control.v1.SessionControl/GetWebResearchGrant"
                | "/zenagent.control.v1.RuntimeControl/ManageWebResultCache"
                | "/zenagent.control.v1.SessionControl/CreateWebResearchGrant"
                | "/zenagent.control.v1.SessionControl/RevokeWebResearchGrant"
                | "/zenagent.control.v1.SessionControl/GetPendingTurnInteraction"
                | "/zenagent.control.v1.SessionControl/SetSessionPlanMode"
                | "/zenagent.control.v1.SessionControl/ResolveTurnInteraction"
                | "/zenagent.control.v1.SessionControl/ListSessions"
                | "/zenagent.control.v1.SessionControl/ValidateSessionResourcePath"
                | "/zenagent.control.v1.SessionControl/GetSessionTranscript"
                | "/zenagent.control.v1.SessionControl/WatchSessionEvents"
                | "/zenagent.control.v1.TaskControl/GetTask"
                | "/zenagent.control.v1.TaskControl/ListTasks"
                | "/zenagent.control.v1.TaskControl/CancelTask"
                | "/zenagent.control.v1.ProviderControl/SwitchModel"
                | "/zenagent.control.v1.ProviderControl/SwitchProviderProfile"
                | "/zenagent.control.v1.ChannelControl/SetChannelEnabled"
                | "/zenagent.control.v1.SkillControl/ListSkillCatalog"
                | "/zenagent.control.v1.SkillControl/ExplainSkillCatalog"
                | "/zenagent.control.v1.SkillControl/RecommendSkills"
                | "/zenagent.control.v1.SkillControl/ListSkillPackages"
                | "/zenagent.control.v1.SkillControl/InspectSkillPackage"
                | "/zenagent.control.v1.SkillControl/ViewSkillPackageFile"
                | "/zenagent.control.v1.SkillControl/SetSkillPackageState"
                | "/zenagent.control.v1.SkillControl/ExplainSkillPackage"
                | "/zenagent.control.v1.SkillControl/GetSkillUsage"
                | "/zenagent.control.v1.SkillControl/PrepareSkillUse"
                | "/zenagent.control.v1.SkillControl/ConfirmSkillUse"
                | "/zenagent.control.v1.SkillControl/PreviewSkillForSession"
                | "/zenagent.control.v1.SkillControl/ResolveSkillAttachmentProposal"
                | "/zenagent.control.v1.SkillControl/AttachSessionSkill"
                | "/zenagent.control.v1.SkillControl/DetachSessionSkill"
                | "/zenagent.control.v1.SkillControl/GetSessionSkillState"
                | "/zenagent.control.v1.SkillControl/CreateSkillPackage"
                | "/zenagent.control.v1.SkillControl/CheckSkillPackage"
                | "/zenagent.control.v1.SkillControl/DryRunSkillPackage"
                | "/zenagent.control.v1.SkillControl/RecordExplicitSkillFeedback"
                | "/zenagent.control.v1.SkillControl/GetSkillEffectivenessFeedback"
                | "/zenagent.control.v1.SkillControl/ListSkillCandidates"
                | "/zenagent.control.v1.SkillControl/GetSkillCandidate"
                | "/zenagent.control.v1.SkillControl/ReviewSkillCandidate"
                | "/zenagent.control.v1.SkillControl/ImportSkillCandidate"
                | "/zenagent.control.v1.SkillControl/ImportSkillPackage"
                | "/zenagent.control.v1.SkillControl/ExportSkillPackage"
                | "/zenagent.control.v1.SkillControl/ListSkillRegistryEntries"
                | "/zenagent.control.v1.SkillControl/ActivateSkillVersion"
                | "/zenagent.control.v1.SkillControl/DisableSkillRegistryEntry"
                | "/zenagent.control.v1.SkillControl/RetireSkillRegistryEntry"
                | "/zenagent.control.v1.SkillControl/RollbackSkillRegistryEntry"
        );
        let execution = self.is_data_ready()
            && matches!(
                path,
                "/zenagent.control.v1.SessionControl/SubmitPrompt"
                    | "/zenagent.control.v1.ApprovalControl/RespondApproval"
            );
        if ![WHO, REVOKE].contains(&path) && !scoped && !execution {
            return Err(tonic::Status::permission_denied("team.migration_required"));
        }
        Ok(Some(actor))
    }
}
fn bearer(headers: &HeaderMap) -> Option<&str> {
    let mut all = headers.get_all("authorization").iter();
    let value = all.next()?.to_str().ok()?;
    if all.next().is_some() {
        return None;
    }
    let token = value.strip_prefix("Bearer ")?;
    (!token.is_empty() && !token.bytes().any(|b| b.is_ascii_whitespace())).then_some(token)
}

/// One asynchronous layer covers every generated service, including future RPCs.
#[derive(Clone)]
pub struct TeamGrpcLayer(pub TeamIngress);
#[derive(Clone)]
pub struct TeamGrpcService<S> {
    inner: S,
    ingress: TeamIngress,
}
impl<S> Layer<S> for TeamGrpcLayer {
    type Service = TeamGrpcService<S>;
    fn layer(&self, inner: S) -> Self::Service {
        TeamGrpcService {
            inner,
            ingress: self.0.clone(),
        }
    }
}
impl<S> Service<http::Request<tonic::body::BoxBody>> for TeamGrpcService<S>
where
    S: Service<
            http::Request<tonic::body::BoxBody>,
            Response = http::Response<tonic::body::BoxBody>,
        > + Clone
        + Send
        + 'static,
    S::Future: Send + 'static,
    S::Error: Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future =
        Pin<Box<dyn Future<Output = std::result::Result<Self::Response, Self::Error>> + Send>>;
    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<std::result::Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }
    fn call(&mut self, mut request: http::Request<tonic::body::BoxBody>) -> Self::Future {
        let replacement = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, replacement);
        let ingress = self.ingress.clone();
        Box::pin(async move {
            if ingress.team_enforced() && request.method() != http::Method::POST {
                return Ok(tonic::Status::permission_denied("request_not_permitted").into_http());
            }
            match ingress
                .grpc_authorize(request.headers(), request.uri())
                .await
            {
                Ok(actor) => {
                    if let Some(actor) = actor {
                        request.extensions_mut().insert(actor);
                    }
                    inner.call(request).await
                }
                Err(status) => Ok(status.into_http()),
            }
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartInput {
    device_kind: String,
    label: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PollInput {
    device_secret: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfirmInput {
    user_code: String,
    csrf: String,
    /// Absent on the first submit: show the device before binding anything.
    authorize: Option<String>,
}
#[derive(Deserialize)]
struct CallbackInput {
    state: String,
    code: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RedeemPairingInput {
    pairing_code: String,
    device_kind: String,
    #[serde(default)]
    label: String,
}
fn failure(status: StatusCode, code: &str) -> Response {
    zen_agent_http::team::TeamApiError::from_code(status, code.to_owned()).into_response()
}
fn named_cookie<'a>(headers: &'a HeaderMap, target: &str) -> Option<&'a str> {
    let mut found = None;
    for header in headers.get_all("cookie") {
        for part in header.to_str().ok()?.split(';') {
            if let Some((name, value)) = part.trim().split_once('=') {
                if name == target {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(value);
                }
            }
        }
    }
    found
}
fn cookie(headers: &HeaderMap) -> Option<&str> {
    named_cookie(headers, COOKIE)
}
fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    named_cookie(headers, SESSION_COOKIE)
}
fn has_valid_web_csrf(headers: &HeaderMap, origin: &str) -> bool {
    headers.get("origin").and_then(|v| v.to_str().ok()) == Some(origin)
        && headers.get(WEB_CSRF_HEADER).and_then(|v| v.to_str().ok()) == Some("web")
}
fn session_cookie_header(origin: &str, value: &str, max_age: u32) -> http::HeaderValue {
    let secure = if origin.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    format!(
        "{SESSION_COOKIE}={value}; Path=/; HttpOnly; SameSite=Strict{secure}; Max-Age={max_age}"
    )
    .parse()
    .expect("valid session cookie header")
}
fn poll_json(value: LoginPoll) -> Value {
    match value {
        LoginPoll::Pending => json!({"status":"authorization_pending"}),
        LoginPoll::SlowDown => json!({"status":"slow_down","interval":5}),
        LoginPoll::Token {
            token,
            user_id,
            expires_in,
        } => {
            json!({"status":"complete","token":token,"user_id":user_id.0.to_string(),"expires_in":expires_in})
        }
    }
}
pub fn router(ingress: TeamIngress) -> Router {
    Router::new()
        .merge(crate::workspace_files::router())
        .merge(crate::team_sessions::router())
        .merge(crate::team_governance::router())
        .merge(crate::team_management::router())
        .merge(crate::team_skills::router())
        .merge(crate::team_web::router())
        .merge(crate::repository::router())
        .route("/auth/device/start", post(start))
        .route("/auth/device/poll", post(poll))
        .route("/auth/device", get(confirm_page).post(confirm))
        .route("/auth/feishu/callback", get(callback))
        .route("/auth/pairing/redeem", post(redeem_pairing))
        .route("/api/v1/me", get(me))
        .route("/api/v1/team/:kind/:id", get(stored_resource))
        .route("/api/v1/team/document_exports/:id/pdf", get(document_pdf))
        .route(
            "/api/v1/team/document_exports/:id/pages/:page",
            get(document_page),
        )
        .route("/auth/token/revoke", post(revoke))
        .route("/health/live", get(|| async { Json(json!({"live":true})) }))
        .route(
            "/health/ready",
            get(|State(ingress): State<TeamIngress>| async move {
                let ready = ingress.is_data_ready();
                (
                    health_status(ready),
                    Json(json!({"ready":ready,"data_ready":ready})),
                )
            }),
        )
        .route(
            "/health/execution",
            get(|State(ingress): State<TeamIngress>| async move {
                let available = ingress.execution_available().await;
                (
                    health_status(available),
                    Json(json!({"execution_available":available})),
                )
            }),
        )
        .fallback(|| async { failure(StatusCode::FORBIDDEN, "team.migration_required") })
        .layer(axum::extract::DefaultBodyLimit::max(8192))
        .layer(axum::middleware::from_fn_with_state(
            ingress.clone(),
            http_authorize,
        ))
        .with_state(ingress)
}
fn health_status(ready: bool) -> StatusCode {
    if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}
async fn http_authorize(
    State(ingress): State<TeamIngress>,
    mut request: Request,
    next: Next,
) -> Response {
    let is_team_web = crate::team_web::is_public_asset(request.method(), request.uri().path());
    let is_team_web_redirect =
        crate::team_web::is_public_redirect(request.method(), request.uri().path());
    let mut response = if zen_agent_http::validate_request_headers(
        request.headers(),
        request.uri(),
        &ingress.authority,
        &ingress.origin,
    )
    .is_err()
    {
        failure(StatusCode::FORBIDDEN, "request_not_permitted")
    } else if let Some(retry_after) =
        zen_agent_http::team::TeamRateLimiter::classify(request.method(), request.uri().path())
            .and_then(|bucket| {
                let client_key =
                    zen_agent_http::team::TeamRateLimiter::client_key(request.headers());
                ingress.rate_limiter.check(bucket, &client_key).err()
            })
    {
        zen_agent_http::team::TeamRateLimiter::too_many_requests_response(retry_after)
    } else {
        let public = matches!(
            (request.method().as_str(), request.uri().path()),
            (
                "POST",
                "/auth/device/start"
                    | "/auth/device/poll"
                    | "/auth/device"
                    | "/auth/pairing/redeem"
            ) | (
                "GET",
                "/auth/device"
                    | "/auth/feishu/callback"
                    | "/health/live"
                    | "/health/ready"
                    | "/health/execution"
            )
        );
        if request.method() == http::Method::POST
            && request.uri().path() == "/auth/device"
            && request
                .headers()
                .get("origin")
                .and_then(|v| v.to_str().ok())
                != Some(&ingress.origin)
        {
            failure(StatusCode::FORBIDDEN, "request_not_permitted")
        } else if public || is_team_web || is_team_web_redirect {
            next.run(request).await
        } else {
            let credential = bearer(request.headers())
                .map(|t| (t, false))
                .or_else(|| session_cookie(request.headers()).map(|t| (t, true)));
            if let (Some(auth), Some((token, via_cookie))) = (&ingress.auth, credential) {
                if via_cookie
                    && !matches!(request.method(), &http::Method::GET | &http::Method::HEAD)
                    && !has_valid_web_csrf(request.headers(), &ingress.origin)
                {
                    failure(StatusCode::FORBIDDEN, "request_not_permitted")
                } else {
                    match auth.authenticate(token, ExecutionOrigin::RemoteHttp).await {
                        Ok(actor) => {
                            let token_hash =
                                TeamTokenHash(zen_agent_app::team_auth::credential_hash(token));
                            request.extensions_mut().insert(token_hash);
                            request.extensions_mut().insert(actor);
                            next.run(request).await
                        }
                        Err(_) => failure(StatusCode::UNAUTHORIZED, "invalid_token"),
                    }
                }
            } else {
                failure(StatusCode::UNAUTHORIZED, "invalid_token")
            }
        }
    };
    // Extractor failures are redacted as well: never return submitted code/cookie/token text.
    if response.status().is_client_error()
        && !response
            .headers()
            .get("content-type")
            .is_some_and(|v| v == "application/json")
    {
        response = failure(response.status(), "invalid_input");
    }
    for (key, value) in [
        ("cache-control", "no-store"),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        (
            "content-security-policy",
            if is_team_web {
                "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'"
            } else {
                "default-src 'none'; form-action 'self'; frame-ancestors 'none'"
            },
        ),
    ] {
        response.headers_mut().insert(
            http::header::HeaderName::from_static(key),
            http::HeaderValue::from_static(value),
        );
    }
    response
}
async fn start(State(s): State<TeamIngress>, Json(input): Json<StartInput>) -> Response {
    let Some(auth) = s.auth.filter(|auth| auth.has_oauth_provider()) else {
        return failure(StatusCode::SERVICE_UNAVAILABLE, "login_not_configured");
    };
    match auth.start(&input.device_kind,&input.label).await{
        Ok(r)=>Json(json!({"device_secret":r.device_secret,"user_code":r.user_code,"verification_uri":s.verification_uri,"expires_in":r.expires_in,"interval":r.interval})).into_response(),
        Err(_)=>failure(StatusCode::BAD_REQUEST,"login_unavailable"),
    }
}
async fn poll(State(s): State<TeamIngress>, Json(input): Json<PollInput>) -> Response {
    let Some(auth) = s.auth.filter(|auth| auth.has_oauth_provider()) else {
        return failure(StatusCode::SERVICE_UNAVAILABLE, "login_not_configured");
    };
    match auth.poll(&input.device_secret).await {
        Ok(value) => Json(poll_json(value)).into_response(),
        Err(_) => failure(StatusCode::BAD_REQUEST, "invalid_login"),
    }
}
async fn confirm_page(State(s): State<TeamIngress>) -> Response {
    let Some(auth) = s.auth.filter(|auth| auth.has_oauth_provider()) else {
        return failure(StatusCode::SERVICE_UNAVAILABLE, "login_not_configured");
    };
    match auth.browser_binding() {
        Ok(binding) => {
            let mut response=Html(format!("<!doctype html><html lang=zh><meta charset=utf-8><title>Zen 设备登录</title><h1>确认 Zen 设备登录</h1><p>仅输入当前设备显示的用户码。</p><form method=post action=/auth/device><label>用户码 <input name=user_code maxlength=10 required></label><input type=hidden name=csrf value=\"{}\"><button>继续飞书登录</button></form></html>",binding.csrf)).into_response();
            response.headers_mut().insert(
                http::header::SET_COOKIE,
                format!(
                    "{COOKIE}={}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=300",
                    binding.cookie
                )
                .parse()
                .unwrap(),
            );
            response
        }
        Err(_) => failure(StatusCode::SERVICE_UNAVAILABLE, "login_unavailable"),
    }
}
async fn confirm(
    State(s): State<TeamIngress>,
    headers: HeaderMap,
    axum::Form(input): axum::Form<ConfirmInput>,
) -> Response {
    let (Some(auth), Some(cookie)) = (s.auth, cookie(&headers)) else {
        return failure(StatusCode::BAD_REQUEST, "invalid_browser");
    };
    if auth.verify_browser(&input.csrf, cookie).is_err() {
        return failure(StatusCode::BAD_REQUEST, "invalid_browser");
    }
    // Device-flow phishing guard: the human must see which device they are authorizing
    // before any state is bound or any provider redirect happens.
    if input.authorize.as_deref() != Some("1") {
        return match auth.device_summary(&input.user_code).await {
            Ok(summary) => {
                Html(consent_page(&input.user_code, &input.csrf, &summary)).into_response()
            }
            Err(_) => failure(StatusCode::BAD_REQUEST, "invalid_login"),
        };
    }
    match auth
        .begin_oauth(&input.user_code, &input.csrf, cookie)
        .await
    {
        Ok(url) => Redirect::to(&url).into_response(),
        Err(_) => failure(StatusCode::BAD_REQUEST, "invalid_login"),
    }
}
/// Labels are client-supplied at start; escape before rendering into the consent page.
fn escape_html(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(character),
        }
    }
    out
}
fn consent_page(code: &str, csrf: &str, summary: &zen_agent_ports::LoginRequestSummary) -> String {
    format!(
        "<!doctype html><html lang=zh><meta charset=utf-8><title>确认授权设备</title>\
         <h1>确认授权设备</h1><p>设备类型：{kind}</p><p>设备标签：{label}</p>\
         <p>仅当这与你自己正在登录的设备一致时才继续。</p>\
         <form method=post action=/auth/device>\
         <input type=hidden name=user_code value=\"{code}\">\
         <input type=hidden name=csrf value=\"{csrf}\">\
         <input type=hidden name=authorize value=1>\
         <button>确认并继续飞书登录</button></form></html>",
        kind = escape_html(&summary.device_kind),
        label = escape_html(&summary.label),
        code = escape_html(code),
        csrf = escape_html(csrf),
    )
}
async fn callback(
    State(s): State<TeamIngress>,
    headers: HeaderMap,
    axum::extract::Query(input): axum::extract::Query<CallbackInput>,
) -> Response {
    let (Some(auth), Some(cookie)) = (s.auth, cookie(&headers)) else {
        return failure(StatusCode::BAD_REQUEST, "invalid_browser");
    };
    match auth.callback(&input.state,cookie,&input.code).await{
        Ok(())=>Html("<!doctype html><meta charset=utf-8><title>Zen 登录已确认</title><p>登录已确认，请返回设备。</p>").into_response(),
        Err(_)=>failure(StatusCode::BAD_REQUEST,"login_failed_restart_required"),
    }
}
async fn me(axum::Extension(actor): axum::Extension<ActorContext>) -> Json<Value> {
    Json(
        json!({"user_id":actor.user_id().0.to_string(),"display_name":actor.display_name(),"org_role":actor.org_role().as_str()}),
    )
}
async fn redeem_pairing(
    State(s): State<TeamIngress>,
    headers: HeaderMap,
    Json(input): Json<RedeemPairingInput>,
) -> Response {
    let Some(auth) = &s.auth else {
        return failure(StatusCode::SERVICE_UNAVAILABLE, "login_not_configured");
    };
    if input.device_kind == "web" && !has_valid_web_csrf(&headers, &s.origin) {
        return failure(StatusCode::FORBIDDEN, "request_not_permitted");
    }
    let redeemed = match auth
        .redeem_pairing_code(&input.pairing_code, &input.device_kind, &input.label)
        .await
    {
        Ok(redeemed) => redeemed,
        Err(_) => return failure(StatusCode::BAD_REQUEST, "invalid_pairing_code"),
    };
    if input.device_kind == "web" {
        let mut response = Json(json!({
            "user_id": redeemed.user_id.0.to_string(),
            "expires_in": redeemed.expires_in,
            "auth_mode": "cookie",
        }))
        .into_response();
        response.headers_mut().insert(
            http::header::SET_COOKIE,
            session_cookie_header(&s.origin, &redeemed.token, redeemed.expires_in),
        );
        response
    } else {
        Json(json!({
            "token": redeemed.token,
            "user_id": redeemed.user_id.0.to_string(),
            "expires_in": redeemed.expires_in,
            "auth_mode": "bearer",
        }))
        .into_response()
    }
}
async fn revoke(State(s): State<TeamIngress>, headers: HeaderMap) -> Response {
    let credential = bearer(&headers)
        .map(|t| (t, false))
        .or_else(|| session_cookie(&headers).map(|t| (t, true)));
    match (&s.auth, credential) {
        (Some(auth), Some((token, via_cookie))) => match auth.revoke(token).await {
            Ok(()) => {
                let mut response = StatusCode::NO_CONTENT.into_response();
                if via_cookie {
                    response.headers_mut().insert(
                        http::header::SET_COOKIE,
                        session_cookie_header(&s.origin, "", 0),
                    );
                }
                response
            }
            Err(_) => failure(StatusCode::UNAUTHORIZED, "invalid_token"),
        },
        _ => failure(StatusCode::UNAUTHORIZED, "invalid_token"),
    }
}

#[tonic::async_trait]
impl team_auth_control_server::TeamAuthControl for TeamIngress {
    async fn start_device_login(
        &self,
        request: tonic::Request<StartDeviceLoginRequest>,
    ) -> std::result::Result<tonic::Response<StartDeviceLoginReply>, tonic::Status> {
        let input = request.into_inner();
        let auth = self
            .auth
            .as_ref()
            .ok_or_else(|| tonic::Status::unavailable("login_not_configured"))?;
        let r = auth
            .start(&input.device_kind, &input.label)
            .await
            .map_err(|_| tonic::Status::invalid_argument("login_unavailable"))?;
        Ok(tonic::Response::new(StartDeviceLoginReply {
            device_secret: r.device_secret,
            user_code: r.user_code,
            verification_uri: self.verification_uri.clone(),
            expires_in: r.expires_in,
            interval: r.interval,
        }))
    }
    async fn poll_device_login(
        &self,
        request: tonic::Request<PollDeviceLoginRequest>,
    ) -> std::result::Result<tonic::Response<PollDeviceLoginReply>, tonic::Status> {
        let auth = self
            .auth
            .as_ref()
            .ok_or_else(|| tonic::Status::unavailable("login_not_configured"))?;
        let value = auth
            .poll(&request.into_inner().device_secret)
            .await
            .map_err(|_| tonic::Status::invalid_argument("invalid_login"))?;
        let reply = match value {
            LoginPoll::Pending => PollDeviceLoginReply {
                status: "authorization_pending".into(),
                ..Default::default()
            },
            LoginPoll::SlowDown => PollDeviceLoginReply {
                status: "slow_down".into(),
                ..Default::default()
            },
            LoginPoll::Token {
                token,
                user_id,
                expires_in,
            } => PollDeviceLoginReply {
                status: "complete".into(),
                token,
                user_id: user_id.0.to_string(),
                expires_in,
            },
        };
        Ok(tonic::Response::new(reply))
    }
    async fn who_am_i(
        &self,
        request: tonic::Request<TeamWhoAmIRequest>,
    ) -> std::result::Result<tonic::Response<TeamWhoAmIReply>, tonic::Status> {
        let actor = request
            .extensions()
            .get::<ActorContext>()
            .ok_or_else(|| tonic::Status::unauthenticated("invalid_token"))?;
        Ok(tonic::Response::new(TeamWhoAmIReply {
            user_id: actor.user_id().0.to_string(),
            display_name: actor.display_name().into(),
            org_role: actor.org_role().as_str().into(),
        }))
    }
    async fn revoke_current_token(
        &self,
        request: tonic::Request<RevokeCurrentTokenRequest>,
    ) -> std::result::Result<tonic::Response<RevokeCurrentTokenReply>, tonic::Status> {
        let headers = request.metadata().clone().into_headers();
        let token =
            bearer(&headers).ok_or_else(|| tonic::Status::unauthenticated("invalid_token"))?;
        let auth = self
            .auth
            .as_ref()
            .ok_or_else(|| tonic::Status::unauthenticated("invalid_token"))?;
        auth.revoke(token)
            .await
            .map_err(|_| tonic::Status::unauthenticated("invalid_token"))?;
        Ok(tonic::Response::new(RevokeCurrentTokenReply {}))
    }
}

async fn stored_resource(
    State(ingress): State<TeamIngress>,
    axum::Extension(actor): axum::Extension<ActorContext>,
    axum::extract::Path((kind, id)): axum::extract::Path<(String, String)>,
) -> Response {
    use zen_agent_ports::mobile_access::TeamStoredResourceKind as Kind;
    let kind = match kind.as_str() {
        "artifacts" => Kind::Artifact,
        "outputs" => Kind::Output,
        "document_exports" => Kind::DocumentExport,
        _ => return failure(StatusCode::NOT_FOUND, "resource_not_found"),
    };
    let Some((runtime, access)) = ingress.resources else {
        return failure(StatusCode::NOT_FOUND, "resource_not_found");
    };
    match zen_agent_app::team_resources::TeamResourceService::new(runtime)
        .stored_resource(&actor, access.as_ref(), kind, &id)
        .await
    {
        Ok(Some(value)) => Json(value).into_response(),
        Ok(None) => failure(StatusCode::NOT_FOUND, "resource_not_found"),
        Err(_) => failure(StatusCode::NOT_FOUND, "resource_not_found"),
    }
}
async fn download(
    ingress: TeamIngress,
    actor: ActorContext,
    id: String,
    kind: zen_agent_domain::document_delivery::DocumentBlobKind,
    page: u16,
) -> Response {
    let Some((runtime, access)) = ingress.resources else {
        return failure(StatusCode::NOT_FOUND, "resource_not_found");
    };
    let mime = if page == 0 {
        "application/pdf"
    } else {
        "image/png"
    };
    let result = if let Some(files) = ingress.workspace_files {
        files
            .read_legacy_document(&actor, &access, &id, kind, page)
            .await
    } else {
        zen_agent_app::team_resources::TeamResourceService::new(runtime)
            .document_blob(&actor, access.as_ref(), &id, kind, page)
            .await
    };
    match result {
        Ok(bytes) => (
            [
                ("content-type", mime),
                ("content-disposition", "attachment"),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => failure(StatusCode::NOT_FOUND, "resource_not_found"),
    }
}
async fn document_pdf(
    State(ingress): State<TeamIngress>,
    axum::Extension(actor): axum::Extension<ActorContext>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    download(
        ingress,
        actor,
        id,
        zen_agent_domain::document_delivery::DocumentBlobKind::Pdf,
        0,
    )
    .await
}
async fn document_page(
    State(ingress): State<TeamIngress>,
    axum::Extension(actor): axum::Extension<ActorContext>,
    axum::extract::Path((id, page)): axum::extract::Path<(String, u16)>,
) -> Response {
    download(
        ingress,
        actor,
        id,
        zen_agent_domain::document_delivery::DocumentBlobKind::PagePng,
        page,
    )
    .await
}

#[cfg(test)]
#[path = "team_auth_bridge_tests.rs"]
mod bridge_tests;
