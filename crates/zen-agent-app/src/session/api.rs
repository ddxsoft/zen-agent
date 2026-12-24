use crate::retrieval::research_grant::VerifiedWebResearchTurn;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::fmt;
use std::sync::{Arc, Mutex};

/// Unforgeable in-process proof constructed only by [`LocalWorkbenchTokenVerifier::verify_bearer`].
/// Never implement `Deserialize`.
#[derive(Debug, Clone, Copy)]
pub struct LocalWorkbenchAuthProof {
    _sealed: (),
}

/// Constant-time bearer verifier that mints [`LocalWorkbenchAuthProof`] without
/// retaining the plaintext bootstrap token in memory.
#[derive(Clone)]
pub struct LocalWorkbenchTokenVerifier {
    hmac_key: [u8; 32],
    expected_mac: [u8; 32],
    expected_len: usize,
}

impl fmt::Debug for LocalWorkbenchTokenVerifier {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("LocalWorkbenchTokenVerifier(<redacted>)")
    }
}

impl LocalWorkbenchTokenVerifier {
    pub fn new(bootstrap_token: &str) -> anyhow::Result<Self> {
        if bootstrap_token.is_empty() || bootstrap_token.chars().any(char::is_whitespace) {
            anyhow::bail!("workbench.invalid_bootstrap_token");
        }
        let mut hmac_key = [0u8; 32];
        getrandom::fill(&mut hmac_key)
            .map_err(|_| anyhow::anyhow!("workbench.token_verifier_init_failed"))?;
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&hmac_key)
            .map_err(|_| anyhow::anyhow!("workbench.token_verifier_init_failed"))?;
        mac.update(bootstrap_token.as_bytes());
        let expected_mac: [u8; 32] = mac.finalize().into_bytes().into();
        Ok(Self {
            hmac_key,
            expected_mac,
            expected_len: bootstrap_token.len(),
        })
    }

    pub fn verify_bearer(&self, presented_token: &str) -> Option<LocalWorkbenchAuthProof> {
        if presented_token.is_empty() || presented_token.chars().any(char::is_whitespace) {
            return None;
        }
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&self.hmac_key).ok()?;
        mac.update(presented_token.as_bytes());
        let mac_ok = mac.verify_slice(&self.expected_mac).is_ok();
        if mac_ok && presented_token.len() == self.expected_len {
            Some(LocalWorkbenchAuthProof { _sealed: () })
        } else {
            None
        }
    }
}

/// Opaque, in-process server-composition context. Never deserialize this from a
/// protocol request or infer it from metadata/turn ids. Loopback is deployment
/// provenance, not user authentication.
#[derive(Debug, Clone)]
pub struct TrustedIngressContext {
    actor: Option<zen_agent_domain::ActorContext>,
    origin: Option<zen_agent_domain::ExecutionOrigin>,
    local_reusable: bool,
    acp_ack: bool,
    interaction_capabilities: Vec<zen_agent_domain::InteractionKind>,
    web_research_turn: Option<Arc<Mutex<Option<VerifiedWebResearchTurn>>>>,
    subagent_preset: Option<zen_agent_domain::SubagentPreset>,
    // Set only by observed local transport provenance; persisted restrictions
    // cannot restore current-turn history authority.
    history_local_provenance: bool,
    local_workbench: bool,
}

impl TrustedIngressContext {
    pub fn with_web_research_subagents(self) -> anyhow::Result<Self> {
        let mut trusted=self.with_readonly_subagents()?;
        trusted.subagent_preset=Some(zen_agent_domain::SubagentPreset::WebResearch);
        Ok(trusted)
    }
    pub fn with_readonly_subagents(mut self) -> anyhow::Result<Self> {
        use zen_agent_domain::ExecutionOrigin;
        anyhow::ensure!(
            self.allows_history()
                || (self.origin == Some(ExecutionOrigin::RemoteHttp) && self.actor.is_some()),
            "subagent.not_found_or_forbidden"
        );
        self.subagent_preset = Some(zen_agent_domain::SubagentPreset::Readonly);
        Ok(self)
    }

    pub(crate) fn subagent_preset_for(
        &self,
        owner: zen_agent_domain::UserId,
    ) -> anyhow::Result<Option<zen_agent_domain::SubagentPreset>> {
        if self.subagent_preset.is_some() {
            anyhow::ensure!(self.allows_history_for_owner(owner), "subagent.not_found_or_forbidden");
        }
        Ok(self.subagent_preset)
    }
    #[cfg(feature = "web-test-fixture")]
    pub fn with_verified_web_research_turn_for_fixture(
        mut self,
        proof: VerifiedWebResearchTurn,
    ) -> Self {
        self.web_research_turn = Some(Arc::new(Mutex::new(Some(proof))));
        self
    }

    pub(crate) fn take_verified_web_research_turn(
        &self,
        session: &zen_agent_domain::SessionRecord,
        turn_id: &str,
    ) -> Option<VerifiedWebResearchTurn> {
        use zen_agent_domain::{ExecutionOrigin, UserId};
        let origin = self.origin?;
        let allowed_origin = if session.owner_id == UserId::local_single_user() {
            self.allows_history()
        } else {
            origin == ExecutionOrigin::RemoteHttp
                && self
                    .actor
                    .as_ref()
                    .is_some_and(|actor| actor.user_id() == session.owner_id)
        };
        if !allowed_origin {
            return None;
        }
        let mut pending = self.web_research_turn.as_ref()?.lock().ok()?;
        if pending
            .as_ref()?
            .matches_session(session, turn_id, origin, time::OffsetDateTime::now_utc())
        {
            pending.take()
        } else {
            None
        }
    }

    pub fn with_interaction_capabilities(mut self, capabilities: Vec<zen_agent_domain::InteractionKind>) -> Self {
        self.interaction_capabilities = capabilities;
        self
    }

    pub(crate) fn interaction_capabilities(&self, owner: zen_agent_domain::UserId) -> &[zen_agent_domain::InteractionKind] {
        use zen_agent_domain::{ExecutionOrigin, UserId};
        let allowed = if owner == UserId::local_single_user() {
            self.allows_history()
        } else {
            self.actor.as_ref().is_some_and(|actor| actor.user_id() == owner)
                && matches!(self.origin, Some(ExecutionOrigin::RemoteHttp | ExecutionOrigin::RemoteSse))
        };
        if allowed { &self.interaction_capabilities } else { &[] }
    }

    pub fn with_actor(mut self, actor: zen_agent_domain::ActorContext) -> anyhow::Result<Self> {
        anyhow::ensure!(
            actor.user_id() != zen_agent_domain::UserId::local_single_user()
                && actor.on_behalf_of().is_none(),
            "team.execution.denied"
        );
        self.actor = Some(actor);
        self.local_reusable = false;
        Ok(self)
    }
    pub fn actor(&self) -> Option<&zen_agent_domain::ActorContext> {
        self.actor.as_ref()
    }

    pub fn local_loopback_control_plane(
        listener: std::net::SocketAddr,
        observed_peer: Option<std::net::SocketAddr>,
    ) -> anyhow::Result<Self> {
        if !listener.ip().is_loopback()
            || !observed_peer.is_some_and(|peer| peer.ip().is_loopback())
        {
            anyhow::bail!("approval.ingress.local_provenance_required");
        }
        Ok(Self {
            actor: None,
            origin: Some(zen_agent_domain::ExecutionOrigin::LocalInteractive),
            local_reusable: true,
            acp_ack: false,
            interaction_capabilities: Vec::new(),
            web_research_turn: None,
            subagent_preset: None,
            history_local_provenance: true,
            local_workbench: false,
        })
    }

    pub fn local_workbench(
        listener: std::net::SocketAddr,
        observed_peer: std::net::SocketAddr,
        _proof: LocalWorkbenchAuthProof,
    ) -> anyhow::Result<Self> {
        if !listener.ip().is_loopback() || !observed_peer.ip().is_loopback() {
            anyhow::bail!("approval.ingress.local_provenance_required");
        }
        Ok(Self {
            actor: None,
            origin: Some(zen_agent_domain::ExecutionOrigin::LocalInteractive),
            local_reusable: true,
            acp_ack: false,
            interaction_capabilities: Vec::new(),
            web_research_turn: None,
            subagent_preset: None,
            history_local_provenance: true,
            local_workbench: true,
        })
    }

    pub fn is_local_workbench(&self) -> bool {
        self.local_workbench
    }

    pub(crate) fn with_local_workbench_provenance(mut self) -> Self {
        self.local_workbench = true;
        self
    }

    pub fn acp_bridge() -> Self {
        Self::restricted(zen_agent_domain::ExecutionOrigin::Acp)
    }
    pub fn channel() -> Self {
        Self::restricted(zen_agent_domain::ExecutionOrigin::Channel)
    }
    pub fn scheduler() -> Self {
        Self::restricted(zen_agent_domain::ExecutionOrigin::Scheduler)
    }
    pub fn remote_http() -> Self {
        Self::restricted(zen_agent_domain::ExecutionOrigin::RemoteHttp)
    }
    pub fn remote_sse() -> Self {
        Self::restricted(zen_agent_domain::ExecutionOrigin::RemoteSse)
    }

    fn restricted(origin: zen_agent_domain::ExecutionOrigin) -> Self {
        Self {
            actor: None,
            origin: Some(origin),
            local_reusable: false,
            acp_ack: origin == zen_agent_domain::ExecutionOrigin::Acp,
            interaction_capabilities: Vec::new(),
            web_research_turn: None,
            subagent_preset: None,
            history_local_provenance: false,
            local_workbench: false,
        }
    }

    pub(crate) fn unclassified() -> Self {
        Self::unclassified_control_plane()
    }
    pub fn unclassified_control_plane() -> Self {
        Self {
            actor: None,
            origin: None,
            local_reusable: false,
            acp_ack: false,
            interaction_capabilities: Vec::new(),
            web_research_turn: None,
            subagent_preset: None,
            history_local_provenance: false,
            local_workbench: false,
        }
    }
    pub fn origin(&self) -> Option<zen_agent_domain::ExecutionOrigin> {
        self.origin
    }
    pub fn allows_reusable(&self) -> bool {
        self.local_reusable
    }

    pub(crate) fn allows_history(&self) -> bool {
        self.history_local_provenance
            && self.local_reusable
            && self.origin == Some(zen_agent_domain::ExecutionOrigin::LocalInteractive)
    }

    pub(crate) fn allows_history_for_owner(&self, owner_id: zen_agent_domain::UserId) -> bool {
        if owner_id == zen_agent_domain::UserId::local_single_user() {
            return self.allows_history();
        }
        self.actor
            .as_ref()
            .is_some_and(|actor| actor.user_id() == owner_id && actor.on_behalf_of().is_none())
            && matches!(
                self.origin,
                Some(
                    zen_agent_domain::ExecutionOrigin::LocalInteractive
                        | zen_agent_domain::ExecutionOrigin::RemoteHttp
                        | zen_agent_domain::ExecutionOrigin::RemoteSse
                )
            )
    }

    pub(crate) fn with_session_restriction(
        mut self,
        restriction: zen_agent_domain::SessionAuthorityRestriction,
    ) -> Self {
        match restriction {
            zen_agent_domain::SessionAuthorityRestriction::LocalCapable => {}
            zen_agent_domain::SessionAuthorityRestriction::Unclassified => {
                self.local_reusable = false
            }
            zen_agent_domain::SessionAuthorityRestriction::Restricted(origin) => {
                self.origin = Some(origin);
                self.local_reusable = false;
            }
        }
        self
    }

    pub(crate) fn from_session_restriction(
        restriction: zen_agent_domain::SessionAuthorityRestriction,
    ) -> Self {
        match restriction {
            zen_agent_domain::SessionAuthorityRestriction::LocalCapable => Self {
                subagent_preset: None,
                actor: None,
                origin: Some(zen_agent_domain::ExecutionOrigin::LocalInteractive),
                local_reusable: true,
                acp_ack: false,
                interaction_capabilities: Vec::new(),
                web_research_turn: None,
                history_local_provenance: false,
                local_workbench: false,
            },
            zen_agent_domain::SessionAuthorityRestriction::Unclassified => {
                Self::unclassified_control_plane()
            }
            zen_agent_domain::SessionAuthorityRestriction::Restricted(origin) => {
                Self::restricted(origin)
            }
        }
    }

    /// Server-generated ingress for a controlled auto-resume wakeup turn.
    ///
    /// It never grants reusable local-history/tool authority and admits the
    /// turn with ack-on-accept so the background terminal path only awaits
    /// prompt admission (never the resumed turn itself).
    pub(crate) fn program_wakeup(
        restriction: zen_agent_domain::SessionAuthorityRestriction,
    ) -> Self {
        let mut context = Self::from_session_restriction(restriction);
        context.local_reusable = false;
        context.history_local_provenance = false;
        context.acp_ack = true;
        context
    }

    pub(crate) fn approval_source(&self) -> zen_agent_domain::ApprovalSource {
        if self
            .origin
            .is_some_and(|origin| origin != zen_agent_domain::ExecutionOrigin::LocalInteractive)
        {
            zen_agent_domain::ApprovalSource::AcpV0150FailClosed
        } else {
            zen_agent_domain::ApprovalSource::ExistingClient
        }
    }

    pub(crate) fn dispatch_mode(&self) -> SubmitPromptDispatchMode {
        if self.acp_ack {
            SubmitPromptDispatchMode::AckOnAccept
        } else {
            SubmitPromptDispatchMode::SyncQuiescent
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitPromptInput {
    pub session_id: String,
    pub turn_id: Option<String>,
    pub prompt_text: String,
    pub skill_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitPromptResult {
    pub session_id: String,
    pub turn_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub assistant_text: String,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub approval_request_id: Option<String>,
    pub approval_request_state: Option<String>,
    pub background_job_id: Option<String>,
    pub background_job_state: Option<String>,
}

/// Opaque, server-owned prompt admission produced before an HTTP 202 ack.
/// The caller executes it asynchronously; the finalized turn/task state is
/// already registered in the cancellation registry so immediate cancel works.
pub struct AdmittedPromptSubmission {
    pub ack: SubmitPromptResult,
    pub(crate) prepared: Option<crate::app::core_types::PreparedPromptSubmit>,
}

impl AdmittedPromptSubmission {
    pub fn is_executable(&self) -> bool {
        self.prepared.is_some()
    }

    pub fn turn_id(&self) -> &str {
        &self.ack.turn_id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitPromptDispatchMode {
    SyncQuiescent,
    AckOnAccept,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmitSubmitPromptProbe {
    pub mode: SubmitPromptDispatchMode,
    pub ack: SubmitPromptResult,
    pub continuation_pending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterruptSessionResult {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub authorization_root: PathBuf,
    pub working_directory: PathBuf,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelTurnInput {
    pub session_id: String,
    pub turn_id: String,
    pub reason: String,
    pub request_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelTurnOutcome {
    Accepted,
    AlreadyCancelling,
    AlreadyTerminal,
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelTurnResult {
    pub session_id: String,
    pub turn_id: String,
    pub outcome: CancelTurnOutcome,
    pub terminal_state: Option<String>,
    pub last_event_sequence: u64,
}

pub type ResumeSessionResult = InterruptSessionResult;
use std::path::PathBuf;

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::ExecutionOrigin;

    #[test]
    fn local_workbench_token_verifier_mints_proof_only_for_exact_token() {
        let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let verifier = LocalWorkbenchTokenVerifier::new(token).expect("verifier");
        assert!(format!("{verifier:?}").contains("redacted"));
        assert!(!format!("{verifier:?}").contains(token));
        assert!(verifier.verify_bearer(token).is_some());
        assert!(verifier.verify_bearer("").is_none());
        assert!(verifier.verify_bearer("wrong").is_none());
        assert!(verifier.verify_bearer(&format!("{token}0")).is_none());
        assert!(verifier.verify_bearer(&token[..63]).is_none());
        assert!(LocalWorkbenchTokenVerifier::new("").is_err());
        assert!(LocalWorkbenchTokenVerifier::new("bad token").is_err());
    }

    #[test]
    fn local_workbench_requires_loopback_listener_and_peer() {
        let verifier =
            LocalWorkbenchTokenVerifier::new("test-bootstrap-token-for-api-unit").unwrap();
        let proof = verifier
            .verify_bearer("test-bootstrap-token-for-api-unit")
            .unwrap();
        for (listener, peer) in [
            ("0.0.0.0:50051", "127.0.0.1:50052"),
            ("127.0.0.1:50051", "192.0.2.1:50052"),
            ("[::]:50051", "[::1]:50052"),
        ] {
            let error = TrustedIngressContext::local_workbench(
                listener.parse().unwrap(),
                peer.parse().unwrap(),
                proof,
            )
            .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("approval.ingress.local_provenance_required"),
                "unexpected error: {error}"
            );
        }
        let dual_family = TrustedIngressContext::local_workbench(
            "127.0.0.1:50051".parse().unwrap(),
            "[::1]:50052".parse().unwrap(),
            proof,
        );
        assert!(dual_family.is_ok());
    }

    #[test]
    fn local_workbench_grants_local_interactive_reusable_context() {
        let verifier =
            LocalWorkbenchTokenVerifier::new("test-bootstrap-token-for-api-unit").unwrap();
        let proof = verifier
            .verify_bearer("test-bootstrap-token-for-api-unit")
            .unwrap();
        let context = TrustedIngressContext::local_workbench(
            "127.0.0.1:50051".parse().unwrap(),
            "127.0.0.1:50052".parse().unwrap(),
            proof,
        )
        .expect("loopback workbench ingress");
        assert_eq!(context.origin(), Some(ExecutionOrigin::LocalInteractive));
        assert!(context.allows_history());
        assert!(context.allows_reusable());
        assert!(context.is_local_workbench());

        let control_plane = TrustedIngressContext::local_loopback_control_plane(
            "127.0.0.1:50051".parse().unwrap(),
            Some("127.0.0.1:50052".parse().unwrap()),
        )
        .unwrap();
        assert!(!control_plane.is_local_workbench());
        for context in [
            TrustedIngressContext::acp_bridge(),
            TrustedIngressContext::channel(),
            TrustedIngressContext::scheduler(),
            TrustedIngressContext::remote_http(),
            TrustedIngressContext::remote_sse(),
            TrustedIngressContext::unclassified_control_plane(),
            TrustedIngressContext::from_session_restriction(
                zen_agent_domain::SessionAuthorityRestriction::LocalCapable,
            ),
            TrustedIngressContext::from_session_restriction(
                zen_agent_domain::SessionAuthorityRestriction::Unclassified,
            ),
            TrustedIngressContext::from_session_restriction(
                zen_agent_domain::SessionAuthorityRestriction::Restricted(
                    ExecutionOrigin::Acp,
                ),
            ),
        ] {
            assert!(!context.is_local_workbench());
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartSessionInput {
    pub requested_working_directory: Option<PathBuf>,
}
