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
        self.submit_prompt(session_id, prompt_text).await?;
        Ok(self.chat_model.captured_messages())
    }

    pub fn captured_messages_for_test(&self) -> Vec<ModelMessage> {
        self.chat_model.captured_messages()
    }

    pub fn captured_requests_for_test(&self) -> Vec<ChatCompletionRequest> {
        self.chat_model.captured_requests()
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
    pub fn session(&self) -> SessionAppService<'_, Self> {
        SessionAppService::new(self)
    }

    pub fn task(
        &self,
    ) -> TaskAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    where
        T: TaskGraphStorePort + TaskDelegationPlanStorePort,
    {
        TaskAppService::new(
            self.runtime_architecture_ref(),
            self.task_store_ref(),
            self,
            self,
        )
    }

    pub fn memory(
        &self,
    ) -> MemoryAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        MemoryAppService::new(self.runtime_architecture.memory_service())
    }

    pub fn learning(
        &self,
    ) -> LearningAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        LearningAppService::new(self.runtime_architecture.learning_service())
    }

    pub fn channel(
        &self,
    ) -> ChannelAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        ChannelAppService::new(self)
    }

    pub fn stewardship(
        &self,
    ) -> StewardshipAppService<
        '_,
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
        StewardshipAppService::new(self)
    }

    pub fn extensions(
        &self,
    ) -> ExtensionsAppService<
        '_,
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
        ExtensionsAppService::new(self)
    }

    pub fn autonomy(
        &self,
    ) -> AutonomyAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        AutonomyAppService::new(self.runtime_architecture.autonomy_service())
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> ExtensionsRuntimeFacade
    for SessionRuntimeAppService<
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
    >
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
    async fn list_extensions(&self) -> Result<ExtensionsCatalogSnapshot> {
        SessionRuntimeAppService::list_extensions(self).await
    }

    async fn refresh_remote_registry(
        &self,
        registry_id: String,
    ) -> Result<RemoteRegistryRefreshSnapshot> {
        self.runtime_architecture
            .refresh_remote_registry(registry_id)
            .await
    }

    async fn list_remote_registries(&self) -> Result<Vec<RemoteRegistrySourceOperatorSnapshot>> {
        self.runtime_architecture.list_remote_registries().await
    }

    async fn inspect_remote_registry(
        &self,
        registry_id: String,
    ) -> Result<Option<RemoteRegistrySourceOperatorSnapshot>> {
        self.runtime_architecture
            .inspect_remote_registry(registry_id)
            .await
    }

    async fn list_remote_catalog_entries(
        &self,
        registry_id: String,
    ) -> Result<Vec<RemoteCatalogEntryOperatorSnapshot>> {
        self.runtime_architecture
            .list_remote_catalog_entries(registry_id)
            .await
    }

    async fn inspect_remote_catalog_entry(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> Result<Option<RemoteCatalogEntryOperatorSnapshot>> {
        self.runtime_architecture
            .inspect_remote_catalog_entry(registry_id, entry_id)
            .await
    }

    async fn list_skill_packages(&self) -> Result<Vec<SkillPackageSummarySnapshot>> {
        self.runtime_architecture.list_skill_packages().await
    }

    async fn open_remote_registry_install_review(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot> {
        self.runtime_architecture
            .open_remote_registry_install_review(registry_id, entry_id)
            .await
    }

    async fn approve_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot> {
        self.runtime_architecture
            .approve_remote_registry_install_review(review_id, reviewed_by, review_note)
            .await
    }

    async fn reject_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot> {
        self.runtime_architecture
            .reject_remote_registry_install_review(review_id, reviewed_by, review_note)
            .await
    }

    async fn list_remote_registry_staged_proposals(
        &self,
    ) -> Result<Vec<RemoteRegistryStagedProposalSnapshot>> {
        self.runtime_architecture
            .list_remote_registry_staged_proposals()
            .await
    }

    async fn inspect_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageInspectSnapshot> {
        self.runtime_architecture
            .inspect_skill_package(skill_name)
            .await
    }

    async fn view_skill_package_file(
        &self,
        skill_name: String,
        relative_path: String,
    ) -> Result<SkillPackageFileViewSnapshot> {
        self.runtime_architecture
            .view_skill_package_file(skill_name, relative_path)
            .await
    }

    async fn disable_skill_package(
        &self,
        skill_name: String,
        reason: Option<String>,
    ) -> Result<SkillPackageStateSnapshot> {
        self.runtime_architecture
            .disable_skill_package(skill_name, reason)
            .await
    }

    async fn enable_skill_package(&self, skill_name: String) -> Result<SkillPackageStateSnapshot> {
        self.runtime_architecture
            .enable_skill_package(skill_name)
            .await
    }

    async fn explain_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageExplanationSnapshot> {
        self.runtime_architecture
            .explain_skill_package(skill_name)
            .await
    }

    async fn inspect_skill_package_readiness(&self) -> Result<SkillPackageReadinessSnapshot> {
        self.runtime_architecture
            .inspect_skill_package_readiness()
            .await
    }

    async fn inspect_local_executable_source_readiness_checks(
        &self,
    ) -> Result<Vec<ReadinessCheckSnapshot>> {
        self.runtime_architecture
            .inspect_local_executable_source_readiness_checks()
            .await
    }

    async fn list_executable_source_lifecycles(
        &self,
    ) -> Result<Vec<ExecutableSourceLifecycleSnapshot>> {
        self.runtime_architecture
            .list_executable_source_lifecycles()
            .await
    }

    async fn inspect_executable_source_lifecycle(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleSnapshot> {
        self.runtime_architecture
            .inspect_executable_source_lifecycle(source_kind, source_id)
            .await
    }

    async fn enable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.runtime_architecture
            .enable_executable_source(source_kind, source_id)
            .await
    }

    async fn disable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: Option<String>,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.runtime_architecture
            .disable_executable_source(source_kind, source_id, reason)
            .await
    }

    async fn degrade_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: String,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.runtime_architecture
            .degrade_executable_source(source_kind, source_id, reason)
            .await
    }

    async fn recover_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.runtime_architecture
            .recover_executable_source(source_kind, source_id)
            .await
    }

    async fn record_executable_source_rollback_evidence(
        &self,
        request: ExecutableSourceRollbackEvidenceRequest,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.runtime_architecture
            .record_executable_source_rollback_evidence(request)
            .await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> ChannelRuntimeFacade
    for SessionRuntimeAppService<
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
    >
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
    async fn ensure_builtin_channel_seeds(&self) -> Result<Vec<ChannelSnapshot>> {
        SessionRuntimeAppService::ensure_builtin_channel_seeds(self).await
    }

    async fn list_channels(&self) -> Result<Vec<ChannelSnapshot>> {
        SessionRuntimeAppService::list_channels(self).await
    }

    async fn enable_channel_by_adapter_id(&self, adapter_id: &str) -> Result<ChannelSnapshot> {
        SessionRuntimeAppService::enable_channel_by_adapter_id(self, adapter_id).await
    }

    async fn disable_channel_by_adapter_id(&self, adapter_id: &str) -> Result<ChannelSnapshot> {
        SessionRuntimeAppService::disable_channel_by_adapter_id(self, adapter_id).await
    }

    async fn test_channel_transport(
        &self,
        adapter_id: &str,
    ) -> Result<ChannelTransportTestSnapshot> {
        SessionRuntimeAppService::test_channel_transport(self, adapter_id).await
    }

    async fn poll_channel_transport(
        &self,
        adapter_id: &str,
        cursor: Option<String>,
        limit: usize,
    ) -> Result<ChannelTransportPollSnapshot> {
        SessionRuntimeAppService::poll_channel_transport(self, adapter_id, cursor, limit).await
    }

    async fn submit_channel_ingress(
        &self,
        request: ChannelIngressRequest,
    ) -> Result<ChannelIngressResult> {
        SessionRuntimeAppService::submit_channel_ingress(self, request).await
    }

    async fn upsert_feishu_channel_config(
        &self,
        config: FeishuChannelConfig,
    ) -> Result<FeishuChannelConfig> {
        SessionRuntimeAppService::upsert_feishu_channel_config(self, config).await
    }

    async fn submit_feishu_callback_ingress(
        &self,
        request: FeishuCallbackIngressRequest,
        verifier: &(dyn FeishuCallbackVerifierPort + Send + Sync),
    ) -> Result<FeishuCallbackIngressResult> {
        SessionRuntimeAppService::submit_feishu_callback_ingress(self, request, verifier).await
    }

    async fn run_feishu_transport_check(
        &self,
        request: FeishuTransportCheckRequest,
        transport: &(dyn FeishuOutboundTransportPort + Send + Sync),
    ) -> Result<FeishuTransportCheckSnapshot> {
        SessionRuntimeAppService::run_feishu_transport_check(self, request, transport).await
    }

    async fn list_channel_identity_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> Result<Vec<ChannelIdentityBindingSnapshot>> {
        SessionRuntimeAppService::list_channel_identity_bindings(self, adapter_id).await
    }

    async fn approve_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot> {
        SessionRuntimeAppService::approve_channel_binding(self, request).await
    }

    async fn reject_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot> {
        SessionRuntimeAppService::reject_channel_binding(self, request).await
    }

    async fn reset_channel_identity_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelIdentityBindingSnapshot>> {
        SessionRuntimeAppService::reset_channel_identity_binding(
            self,
            binding_id,
            reason,
            operator_id,
        )
        .await
    }

    async fn reset_channel_thread_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>> {
        SessionRuntimeAppService::reset_channel_thread_binding(
            self,
            binding_id,
            reason,
            operator_id,
        )
        .await
    }

    async fn rebind_channel_thread(
        &self,
        binding_id: &str,
        session_id: &str,
        workspace_id: String,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>> {
        SessionRuntimeAppService::rebind_channel_thread(
            self,
            binding_id,
            session_id,
            workspace_id,
            reason,
            operator_id,
        )
        .await
    }

    async fn list_channel_thread_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> Result<Vec<ChannelThreadBindingSnapshot>> {
        SessionRuntimeAppService::list_channel_thread_bindings(self, adapter_id).await
    }

    async fn list_channel_binding_decisions(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<Vec<ChannelBindingDecisionSnapshot>> {
        SessionRuntimeAppService::list_channel_binding_decisions(self, Some(adapter_id), limit)
            .await
    }

    async fn list_channel_ingress_diagnostics(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<Vec<ChannelIngressDiagnosticSnapshot>> {
        SessionRuntimeAppService::list_channel_ingress_diagnostics(self, Some(adapter_id), limit)
            .await
    }

    async fn queue_channel_assistant_response(
        &self,
        task_id: &str,
        payload_json: String,
    ) -> Result<QueuedChannelDeliverySnapshot> {
        SessionRuntimeAppService::queue_channel_assistant_response(self, task_id, payload_json)
            .await
    }

    async fn list_channel_delivery_attempts(
        &self,
        limit: usize,
    ) -> Result<Vec<ChannelDeliveryAttemptSnapshot>> {
        SessionRuntimeAppService::list_channel_delivery_attempts(self, limit).await
    }

    async fn tick_channel_delivery(&self, limit: usize) -> Result<ChannelDeliveryTickResult> {
        SessionRuntimeAppService::tick_channel_delivery(self, limit).await
    }

    async fn tick_channel_transport_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<ChannelDeliveryTickResult> {
        SessionRuntimeAppService::tick_channel_transport_delivery(self, adapter_id, limit).await
    }

    async fn tick_feishu_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
        transport: &(dyn FeishuOutboundTransportPort + Send + Sync),
    ) -> Result<ChannelDeliveryTickResult> {
        SessionRuntimeAppService::tick_feishu_delivery(self, adapter_id, limit, transport).await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    DraftFollowUpResumeHandoff
    for SessionRuntimeAppService<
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
    >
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
    async fn execute_draft_resume(
        &self,
        follow_up: FollowUpTask,
        goal: StewardshipGoal,
        request: DraftFollowUpResumeRequest,
    ) -> Result<DraftFollowUpResumeSnapshot> {
        self.execute_draft_resume_handoff(follow_up, goal, request)
            .await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ScheduledAutomationHandoff
    for SessionRuntimeAppService<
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
    >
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
    async fn create_scheduled_automation_approval_request(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: Option<&ScheduleIntent>,
        dedupe_key: &str,
        now: OffsetDateTime,
    ) -> Result<String> {
        self.runtime_architecture
            .create_scheduled_automation_approval_request(
                goal,
                follow_up,
                trigger,
                schedule_intent,
                dedupe_key,
                now,
            )
            .await
    }

    async fn execute_scoped_scheduled_channel_send(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        dedupe_key: &str,
        now: OffsetDateTime,
    ) -> Result<ScheduledAutomationRun> {
        self.runtime_architecture
            .execute_scoped_scheduled_channel_send(
                goal,
                follow_up,
                trigger,
                schedule_intent,
                dedupe_key,
                now,
            )
            .await
    }

    async fn execute_scoped_scheduled_tool_execution(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        dedupe_key: &str,
        now: OffsetDateTime,
    ) -> Result<ScheduledAutomationRun> {
        self.runtime_architecture
            .execute_scoped_scheduled_tool_execution(
                self,
                self,
                goal,
                follow_up,
                trigger,
                schedule_intent,
                dedupe_key,
                now,
            )
            .await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> StewardshipRuntimeFacade
    for SessionRuntimeAppService<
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
    >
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
    async fn create_stewardship_goal(
        &self,
        request: CreateStewardshipGoalRequest,
    ) -> Result<StewardshipGoalSnapshot> {
        SessionRuntimeAppService::create_stewardship_goal(self, request).await
    }

    async fn list_stewardship_goals(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<StewardshipGoalSnapshot>> {
        SessionRuntimeAppService::list_stewardship_goals(self, state, limit).await
    }

    async fn get_stewardship_goal(&self, goal_id: &str) -> Result<Option<StewardshipGoalSnapshot>> {
        SessionRuntimeAppService::get_stewardship_goal(self, goal_id).await
    }

    async fn close_stewardship_goal(
        &self,
        goal_id: &str,
        close_reason: String,
    ) -> Result<Option<StewardshipGoalSnapshot>> {
        SessionRuntimeAppService::close_stewardship_goal(self, goal_id, close_reason).await
    }

    async fn create_follow_up(
        &self,
        request: CreateFollowUpRequest,
    ) -> Result<FollowUpTaskSnapshot> {
        SessionRuntimeAppService::create_follow_up(self, request).await
    }

    async fn create_schedule_intent(
        &self,
        request: CreateScheduleIntentRequest,
    ) -> Result<ScheduleIntentSnapshot> {
        SessionRuntimeAppService::create_schedule_intent(self, request).await
    }

    async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ScheduleIntentSnapshot>> {
        SessionRuntimeAppService::list_schedule_intents(self, workspace_id, state, limit).await
    }

    async fn get_schedule_intent(
        &self,
        schedule_intent_id: &str,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        SessionRuntimeAppService::get_schedule_intent(self, schedule_intent_id).await
    }

    async fn preview_schedule(
        &self,
        request: PreviewScheduleRequest,
    ) -> Result<Option<ScheduleRunPreviewSnapshot>> {
        SessionRuntimeAppService::preview_schedule(self, request).await
    }

    async fn list_upcoming_schedules(
        &self,
        request: ListUpcomingSchedulesRequest,
    ) -> Result<Vec<ScheduleRunPreviewSnapshot>> {
        SessionRuntimeAppService::list_upcoming_schedules(self, request).await
    }

    async fn cancel_schedule_intent(
        &self,
        schedule_intent_id: &str,
        reason: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        SessionRuntimeAppService::cancel_schedule_intent(self, schedule_intent_id, reason).await
    }

    async fn approve_schedule_intent(
        &self,
        schedule_intent_id: &str,
        review_note: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        SessionRuntimeAppService::approve_schedule_intent(self, schedule_intent_id, review_note)
            .await
    }

    async fn reject_schedule_intent(
        &self,
        request: RejectScheduleIntentRequest,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        SessionRuntimeAppService::reject_schedule_intent(self, request).await
    }

    async fn activate_schedule_intent(
        &self,
        request: ActivateScheduleIntentRequest,
    ) -> Result<ActivateScheduleIntentResult> {
        SessionRuntimeAppService::activate_schedule_intent(self, request).await
    }

    async fn list_follow_ups_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<FollowUpTaskSnapshot>> {
        SessionRuntimeAppService::list_follow_ups_for_goal(self, goal_id, limit).await
    }

    async fn get_follow_up(&self, follow_up_task_id: &str) -> Result<Option<FollowUpTaskSnapshot>> {
        SessionRuntimeAppService::get_follow_up(self, follow_up_task_id).await
    }

    async fn cancel_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<Option<FollowUpTaskSnapshot>> {
        SessionRuntimeAppService::cancel_follow_up(self, follow_up_task_id, reason)
            .await
            .map(Some)
    }

    async fn explain_follow_up(&self, follow_up_task_id: &str) -> Result<String> {
        SessionRuntimeAppService::explain_follow_up(self, follow_up_task_id).await
    }

    async fn create_watch_trigger(
        &self,
        request: CreateWatchTriggerRequest,
    ) -> Result<WatchTriggerSnapshot> {
        SessionRuntimeAppService::create_watch_trigger(self, request).await
    }

    async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTriggerSnapshot>> {
        SessionRuntimeAppService::list_watch_triggers_for_goal(self, goal_id, limit).await
    }

    async fn get_watch_trigger(
        &self,
        watch_trigger_id: &str,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        SessionRuntimeAppService::get_watch_trigger(self, watch_trigger_id).await
    }

    async fn pause_recurring_trigger(
        &self,
        request: PauseRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        SessionRuntimeAppService::pause_recurring_trigger(self, request).await
    }

    async fn resume_recurring_trigger(
        &self,
        request: ResumeRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        SessionRuntimeAppService::resume_recurring_trigger(self, request).await
    }

    async fn cancel_recurring_trigger(
        &self,
        request: CancelRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        SessionRuntimeAppService::cancel_recurring_trigger(self, request).await
    }

    async fn evaluate_follow_up_triggers(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<FollowUpSchedulerTickResult> {
        SessionRuntimeAppService::evaluate_follow_up_triggers(self, now, limit).await
    }

    async fn execute_scheduled_automation_runs(
        &self,
        request: ExecuteScheduledAutomationRunsRequest,
    ) -> Result<ScheduledAutomationTickResult> {
        SessionRuntimeAppService::execute_scheduled_automation_runs(self, request).await
    }

    async fn manual_resume_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<FollowUpTaskSnapshot> {
        SessionRuntimeAppService::manual_resume_follow_up(self, follow_up_task_id, reason).await
    }

    async fn draft_resume_follow_up(
        &self,
        request: DraftFollowUpResumeRequest,
    ) -> Result<DraftFollowUpResumeSnapshot> {
        SessionRuntimeAppService::draft_resume_follow_up(self, request).await
    }

    async fn list_ready_follow_ups(&self, limit: usize) -> Result<Vec<FollowUpTaskSnapshot>> {
        SessionRuntimeAppService::list_ready_follow_ups(self, limit).await
    }

    async fn link_task_to_goal_memory(
        &self,
        goal_id: &str,
        task_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        SessionRuntimeAppService::link_task_to_goal_memory(
            self,
            goal_id,
            task_id,
            source_description,
        )
        .await
    }

    async fn link_experience_to_goal_memory(
        &self,
        goal_id: &str,
        experience_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        SessionRuntimeAppService::link_experience_to_goal_memory(
            self,
            goal_id,
            experience_id,
            source_description,
        )
        .await
    }

    async fn link_memory_evidence_chunk_to_goal_memory(
        &self,
        goal_id: &str,
        chunk_id: &str,
    ) -> Result<GoalMemoryLinkSnapshot> {
        SessionRuntimeAppService::link_memory_evidence_chunk_to_goal_memory(self, goal_id, chunk_id)
            .await
    }

    async fn link_profile_fact_to_goal_memory(
        &self,
        goal_id: &str,
        profile_fact_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        SessionRuntimeAppService::link_profile_fact_to_goal_memory(
            self,
            goal_id,
            profile_fact_id,
            source_description,
        )
        .await
    }

    async fn link_skill_version_to_goal_memory(
        &self,
        goal_id: &str,
        skill_version_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        SessionRuntimeAppService::link_skill_version_to_goal_memory(
            self,
            goal_id,
            skill_version_id,
            source_description,
        )
        .await
    }

    async fn list_goal_memory_links(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<GoalMemoryLinkSnapshot>> {
        SessionRuntimeAppService::list_goal_memory_links(self, goal_id, limit).await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ApprovedToolContinuationRunner
    for SessionRuntimeAppService<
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
    >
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn continue_approved_tool_response(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> Result<ApprovalResponseResult> {
        SessionRuntimeAppService::continue_approved_tool_response(self, resolution).await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> TaskTerminalObserver
    for SessionRuntimeAppService<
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
    >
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn observe_terminal_approval_task(
        &self,
        task: zen_agent_domain::TaskRecord,
    ) -> Result<()> {
        SessionRuntimeAppService::observe_terminal_approval_task(self, task).await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    AggregatedDiagnosticsReader
    for SessionRuntimeAppService<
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
    >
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn inspect_aggregated_diagnostics_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> Result<AggregatedDiagnosticsSnapshot> {
        let _ = (session_id, limit);
        Err(anyhow!(
            "session aggregated diagnostics are owned by DiagnosticsService"
        ))
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> SessionDiagnosticsReader
    for SessionRuntimeAppService<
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
    >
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> Result<SessionDiagnosticsSnapshot> {
        SessionRuntimeAppService::inspect_session(self, session_id.to_owned(), 0, 50).await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> SessionAppRuntimePort
    for SessionRuntimeAppService<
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
    >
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn get_session(&self, session_id: String) -> Result<Option<SessionRuntimeSnapshot>> {
        SessionRuntimeAppService::get_session(self, session_id).await
    }

    async fn submit_prompt(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<SubmitPromptResult> {
        SessionRuntimeAppService::submit_prompt(self, session_id, prompt_text).await
    }

    async fn submit_prompt_with_skills(
        &self,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<SubmitPromptResult> {
        SessionRuntimeAppService::submit_prompt_with_skills(
            self,
            session_id,
            prompt_text,
            skill_names,
        )
        .await
    }

    async fn interrupt_session(&self, session_id: String) -> Result<InterruptSessionResult> {
        SessionRuntimeAppService::interrupt_session(self, session_id).await
    }

    async fn resume_session(&self, session_id: String) -> Result<ResumeSessionResult> {
        SessionRuntimeAppService::resume_session(self, session_id).await
    }

    async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> Result<SessionTranscriptSnapshot> {
        SessionRuntimeAppService::get_session_transcript(self, session_id).await
    }

    async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        SessionRuntimeAppService::list_runtime_events_after(self, session_id, after_sequence_no)
            .await
    }

    async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        SessionRuntimeAppService::list_runtime_events_after_bounded(
            self,
            session_id,
            after_sequence_no,
            limit,
        )
        .await
    }

    async fn get_session_budget_usage(&self, session_id: String) -> Result<BudgetUsageAppSnapshot> {
        SessionRuntimeAppService::get_session_budget_usage(self, session_id).await
    }

    async fn inspect_session(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<SessionDiagnosticsSnapshot> {
        SessionRuntimeAppService::inspect_session(self, session_id, after_sequence_no, limit).await
    }

    async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> Result<SessionDiagnosticsSnapshot> {
        SessionRuntimeAppService::inspect_session_diagnostics(self, session_id).await
    }

    fn disable_skill_package_for_test(&self, skill_name: String) {
        SessionRuntimeAppService::disable_skill_package_for_test(self, skill_name);
    }
}

#[async_trait(?Send)]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> SessionCaptureRuntimePort
    for SessionRuntimeAppService<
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
    >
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn submit_prompt_and_capture_messages(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<Vec<ModelMessage>> {
        SessionRuntimeAppService::submit_prompt_and_capture_messages(self, session_id, prompt_text)
            .await
    }

    fn captured_messages_for_test(&self) -> Vec<ModelMessage> {
        SessionRuntimeAppService::captured_messages_for_test(self)
    }

    fn captured_requests_for_test(&self) -> Vec<ChatCompletionRequest> {
        SessionRuntimeAppService::captured_requests_for_test(self)
    }
}

