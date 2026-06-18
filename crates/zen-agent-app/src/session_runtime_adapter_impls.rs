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
    pub fn session(&self) -> SessionAppService<'_, M>
    where
        H: Sync,
    {
        SessionAppService::new(
            self.runtime_architecture_ref(),
            self,
            &self.skill_attachment_policy_source,
            &self.chat_model,
        )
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

    pub fn stewardship(&self) -> StewardshipAppService<'_> {
        StewardshipAppService::new(self.runtime_architecture_ref(), self, self)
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

