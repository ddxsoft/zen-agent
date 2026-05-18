use anyhow::Result;
use zen_agent_domain::{ChatCompletionRequest, ModelMessage};
use zen_agent_ports::{
    ApprovalRequestStorePort, AutonomyStorePort, BackgroundJobStorePort, BudgetLedgerPort,
    ChannelStorePort, ChatModelPort, ContextProjectionStorePort, ExperienceRecordStorePort,
    ExtensionCatalogPort, GatewayBindingStorePort, LearningIntentStorePort,
    MemoryEvidenceStorePort, MemoryStorePort, PolicyEvaluatorPort, ProfileFactStorePort,
    RuntimeEventStorePort, SandboxProfileCatalogPort, SessionStorePort, SkillCandidateStorePort,
    SkillRegistryStorePort, StewardshipStorePort, TaskEventStorePort, TaskStorePort,
    ToolCallStorePort, ToolExecutorPort, ToolRegistryPort,
};

use crate::{
    memory::workflow::retrieval::CapturedMessagesPort,
    session::{
        api::{InterruptSessionResult, ResumeSessionResult, SubmitPromptResult},
        snapshot::{
            BudgetUsageAppSnapshot, RuntimeEventDeltaSnapshot, SessionDiagnosticsSnapshot,
            SessionRuntimeSnapshot, SessionTranscriptSnapshot,
        },
    },
    session_runtime::SessionRuntimeAppService,
};

#[derive(Clone, Copy)]
pub struct SessionAppService<
    'a,
    S,
    E,
    T,
    TE,
    TC,
    AR,
    BJ,
    N,
    P,
    R,
    X,
    M,
    Y,
    Z,
    Q,
    K,
    H,
    I,
    J,
    L,
    G,
    U,
> {
    runtime: &'a SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >,
}

impl<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    SessionAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    pub fn new(
        runtime: &'a SessionRuntimeAppService<
            S,
            E,
            T,
            TE,
            TC,
            AR,
            BJ,
            N,
            P,
            R,
            X,
            M,
            Y,
            Z,
            Q,
            K,
            H,
            I,
            J,
            L,
            G,
            U,
        >,
    ) -> Self {
        Self { runtime }
    }

    pub async fn get_session(&self, session_id: String) -> Result<Option<SessionRuntimeSnapshot>> {
        self.runtime.get_session(session_id).await
    }

    pub async fn submit_prompt(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<SubmitPromptResult> {
        self.runtime.submit_prompt(session_id, prompt_text).await
    }

    pub async fn submit_prompt_with_skills(
        &self,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<SubmitPromptResult> {
        self.runtime
            .submit_prompt_with_skills(session_id, prompt_text, skill_names)
            .await
    }

    pub async fn interrupt_session(&self, session_id: String) -> Result<InterruptSessionResult> {
        self.runtime.interrupt_session(session_id).await
    }

    pub async fn resume_session(&self, session_id: String) -> Result<ResumeSessionResult> {
        self.runtime.resume_session(session_id).await
    }

    pub async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> Result<SessionTranscriptSnapshot> {
        self.runtime.get_session_transcript(session_id).await
    }

    pub async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.runtime
            .list_runtime_events_after(session_id, after_sequence_no)
            .await
    }

    pub async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.runtime
            .list_runtime_events_after_bounded(session_id, after_sequence_no, limit)
            .await
    }

    pub async fn get_session_budget_usage(
        &self,
        session_id: String,
    ) -> Result<BudgetUsageAppSnapshot> {
        self.runtime.get_session_budget_usage(session_id).await
    }

    pub async fn inspect_session(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<SessionDiagnosticsSnapshot> {
        self.runtime
            .inspect_session(session_id, after_sequence_no, limit)
            .await
    }

    pub async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> Result<SessionDiagnosticsSnapshot> {
        self.runtime.inspect_session_diagnostics(session_id).await
    }

    pub fn disable_skill_package_for_test(&self, skill_name: impl Into<String>) {
        self.runtime.disable_skill_package_for_test(skill_name);
    }
}

impl<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    SessionAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort + CapturedMessagesPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    pub async fn submit_prompt_and_capture_messages(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<Vec<ModelMessage>> {
        self.runtime
            .submit_prompt_and_capture_messages(session_id, prompt_text)
            .await
    }

    pub fn captured_messages_for_test(&self) -> Vec<ModelMessage> {
        self.runtime.captured_messages_for_test()
    }

    pub fn captured_requests_for_test(&self) -> Vec<ChatCompletionRequest> {
        self.runtime.captured_requests_for_test()
    }
}

impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    SessionRuntimeAppService<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    pub fn session(
        &self,
    ) -> SessionAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        SessionAppService::new(self)
    }
}
