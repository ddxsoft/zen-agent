use anyhow::Result;
use sqlx::Row;
use sqlx::SqlitePool;

pub async fn apply_schema(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS sessions (
            session_id TEXT PRIMARY KEY,
            owner_id TEXT NOT NULL CHECK(length(trim(owner_id)) > 0),
            project_id TEXT,
            repository_binding_id TEXT,
            repository_binding_version INTEGER,
            base_sha TEXT,
            head_branch TEXT,
            workspace_id TEXT NOT NULL CHECK(length(trim(workspace_id)) > 0),
            lifecycle_state TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            authorization_root TEXT,
            working_directory TEXT
        );
        "#,
    )
    .execute(pool)
    .await?;

    for column in [
        "owner_id",
        "project_id",
        "repository_binding_id",
        "base_sha",
        "head_branch",
    ] {
        ensure_column(pool, "sessions", column, "TEXT").await?;
    }
    ensure_column(pool, "sessions", "repository_binding_version", "INTEGER").await?;
    let unowned: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE owner_id IS NULL OR trim(owner_id)='' OR trim(workspace_id)=''").fetch_one(pool).await?;
    anyhow::ensure!(unowned == 0, "team.migration_required");
    ensure_column(pool, "sessions", "authorization_root", "TEXT").await?;
    ensure_column(pool, "sessions", "working_directory", "TEXT").await?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS ix_sessions_history_scope ON sessions(workspace_id,session_id)",
    )
    .execute(pool)
    .await?;
    // Existing sessions lack trustworthy historical ingress evidence: once-only.
    ensure_column(
        pool,
        "sessions",
        "ingress_authority_restriction",
        "TEXT NOT NULL DEFAULT 'unclassified'",
    )
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS remembered_approval_decisions (
            remembered_approval_id TEXT PRIMARY KEY,
            profile_id TEXT NOT NULL,
            pattern_key TEXT NOT NULL,
            decision TEXT NOT NULL,
            note TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS runtime_events (
            event_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            sequence_no INTEGER NOT NULL,
            event_kind TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            recorded_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id),
            UNIQUE(session_id, sequence_no)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_runtime_events_session_sequence
        ON runtime_events(session_id, sequence_no);

        CREATE INDEX IF NOT EXISTS idx_runtime_events_recorded_at
        ON runtime_events(recorded_at);
        "#,
    )
    .execute(pool)
    .await?;

    super::runtime_event_store::index_context_attempts(pool).await?;
    super::history_schema::apply(pool).await?;
    super::knowledge_feedback_schema::apply(pool).await?;
    super::web_research_grant_store::apply_schema(pool).await?;
    super::research_run_store::apply_schema(pool).await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS remote_registry_refresh_evidence (
            evidence_id TEXT PRIMARY KEY,
            registry_id TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            reason_code TEXT NOT NULL,
            refreshed_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_remote_registry_refresh_evidence_registry_time
        ON remote_registry_refresh_evidence(registry_id, refreshed_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS remote_registry_install_reviews (
            review_id TEXT PRIMARY KEY,
            registry_id TEXT NOT NULL,
            entry_id TEXT NOT NULL,
            decision TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            decided_at TEXT
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_remote_registry_install_reviews_registry_entry
        ON remote_registry_install_reviews(registry_id, entry_id, created_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS remote_registry_staged_proposals (
            proposal_id TEXT PRIMARY KEY,
            review_id TEXT NOT NULL,
            registry_id TEXT NOT NULL,
            entry_id TEXT NOT NULL,
            state TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_remote_registry_staged_proposals_registry_entry
        ON remote_registry_staged_proposals(registry_id, entry_id, created_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS tasks (
            task_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            input_text TEXT NOT NULL,
            lifecycle_state TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    ensure_column(pool, "tasks", "turn_id", "TEXT").await?;
    sqlx::query(
        r#"
        CREATE UNIQUE INDEX IF NOT EXISTS idx_tasks_session_turn_unique
        ON tasks(session_id, turn_id)
        WHERE turn_id IS NOT NULL AND turn_id <> '';
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS turn_interactions (
            interaction_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL REFERENCES sessions(session_id) ON DELETE CASCADE,
            task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE CASCADE,
            workspace_id TEXT NOT NULL,
            owner_id TEXT NOT NULL,
            turn_id TEXT NOT NULL,
            tool_call_id TEXT NOT NULL,
            kind TEXT NOT NULL CHECK(kind IN ('question', 'plan_review')),
            state TEXT NOT NULL CHECK(state IN ('pending', 'resolved', 'cancelled', 'expired')),
            revision INTEGER NOT NULL DEFAULT 0 CHECK(revision >= 0),
            payload_json TEXT NOT NULL,
            checkpoint_json TEXT NOT NULL,
            expires_at_us INTEGER NOT NULL,
            decision_json TEXT,
            result_json TEXT,
            model_start_generation INTEGER CHECK(model_start_generation > 0),
            lease_generation INTEGER NOT NULL DEFAULT 0 CHECK(lease_generation >= 0),
            lease_until_us INTEGER,
            closed INTEGER NOT NULL DEFAULT 0 CHECK(closed IN (0,1)),
            UNIQUE(session_id, turn_id, tool_call_id)
        );
        CREATE UNIQUE INDEX IF NOT EXISTS idx_turn_interactions_reserved_session
        ON turn_interactions(session_id) WHERE closed = 0;
        CREATE INDEX IF NOT EXISTS idx_turn_interactions_pending_expiry
        ON turn_interactions(expires_at_us, interaction_id) WHERE state = 'pending' AND closed = 0;
        CREATE INDEX IF NOT EXISTS idx_turn_interactions_recovery
        ON turn_interactions(lease_until_us, expires_at_us) WHERE decision_json IS NOT NULL AND closed = 0;
        CREATE INDEX IF NOT EXISTS idx_turn_interactions_session_task
        ON turn_interactions(session_id, task_id);
        CREATE VIEW IF NOT EXISTS interaction_session_reservations AS
        SELECT i.session_id FROM turn_interactions i JOIN tasks t ON t.task_id = i.task_id
        WHERE i.closed = 0 OR t.lifecycle_state IN ('PLANNED','EXECUTING','WAITING_TOOL','WAITING_APPROVAL');

        CREATE TABLE IF NOT EXISTS session_plan_mode (
            session_id TEXT PRIMARY KEY REFERENCES sessions(session_id) ON DELETE CASCADE,
            enabled INTEGER NOT NULL CHECK(enabled IN (0,1))
        );
        CREATE TABLE IF NOT EXISTS session_execution_todo (
            session_id TEXT PRIMARY KEY REFERENCES sessions(session_id) ON DELETE CASCADE,
            revision INTEGER NOT NULL CHECK(revision > 0),
            items_json TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS interaction_plans (
            plan_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL REFERENCES sessions(session_id) ON DELETE CASCADE,
            interaction_id TEXT NOT NULL UNIQUE REFERENCES turn_interactions(interaction_id) ON DELETE CASCADE,
            plan_revision INTEGER NOT NULL CHECK(plan_revision > 0),
            digest TEXT NOT NULL,
            markdown TEXT NOT NULL,
            status TEXT NOT NULL CHECK(status IN ('pending','approved','returned','cancelled','expired')),
            feedback TEXT,
            UNIQUE(session_id, plan_revision)
        );
        CREATE UNIQUE INDEX IF NOT EXISTS idx_interaction_plans_pending_session
        ON interaction_plans(session_id) WHERE status = 'pending';
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS task_events (
            event_id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            sequence_no INTEGER NOT NULL,
            event_kind TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            recorded_at TEXT NOT NULL,
            FOREIGN KEY(task_id) REFERENCES tasks(task_id),
            UNIQUE(task_id, sequence_no)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS task_graph_edges (
            edge_id TEXT PRIMARY KEY,
            parent_task_id TEXT NOT NULL,
            child_task_id TEXT NOT NULL UNIQUE,
            relationship_kind TEXT NOT NULL,
            propagation_policy TEXT NOT NULL,
            scope_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            FOREIGN KEY(parent_task_id) REFERENCES tasks(task_id),
            FOREIGN KEY(child_task_id) REFERENCES tasks(task_id),
            CHECK(parent_task_id != child_task_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_task_graph_edges_parent_created
        ON task_graph_edges(parent_task_id, created_at ASC, child_task_id ASC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_task_graph_edges_child
        ON task_graph_edges(child_task_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS delegated_task_plans (
            plan_id TEXT PRIMARY KEY NOT NULL,
            parent_task_id TEXT NOT NULL,
            scope_json TEXT NOT NULL,
            propagation_policy TEXT NOT NULL,
            state TEXT NOT NULL,
            review_reason TEXT NOT NULL,
            child_task_id TEXT,
            created_at TEXT NOT NULL,
            reviewed_at TEXT,
            FOREIGN KEY(parent_task_id) REFERENCES tasks(task_id),
            FOREIGN KEY(child_task_id) REFERENCES tasks(task_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_delegated_task_plans_parent_created
        ON delegated_task_plans(parent_task_id, created_at ASC, plan_id ASC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS experience_records (
            experience_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            task_id TEXT NOT NULL UNIQUE,
            outcome TEXT NOT NULL,
            extraction_status TEXT NOT NULL,
            source_first_sequence_no INTEGER NOT NULL,
            source_last_sequence_no INTEGER NOT NULL,
            summary TEXT NOT NULL,
            signals_json TEXT NOT NULL,
            confidence INTEGER NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id),
            FOREIGN KEY(task_id) REFERENCES tasks(task_id),
            CHECK (source_first_sequence_no >= 1),
            CHECK (source_last_sequence_no >= source_first_sequence_no),
            CHECK (confidence >= 0 AND confidence <= 100)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS learning_intents (
            learning_intent_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            proposed_content TEXT NOT NULL,
            confidence INTEGER NOT NULL,
            risk_label TEXT NOT NULL,
            dedupe_key TEXT NOT NULL,
            review_state TEXT NOT NULL,
            source_session_id TEXT,
            source_task_id TEXT,
            source_goal_id TEXT,
            source_links_json TEXT NOT NULL,
            route_result_json TEXT,
            reviewed_by TEXT,
            review_note TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            UNIQUE(workspace_id, dedupe_key),
            CHECK (confidence >= 0 AND confidence <= 100)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS profile_facts (
            profile_fact_id TEXT PRIMARY KEY,
            owner_id TEXT NOT NULL DEFAULT '00000000-0000-0000-0000-000000000000',
            profile_key TEXT NOT NULL,
            workspace_id TEXT,
            kind TEXT NOT NULL,
            scope TEXT NOT NULL,
            state TEXT NOT NULL,
            value TEXT NOT NULL,
            explanation TEXT NOT NULL,
            confidence INTEGER NOT NULL,
            stable_evidence_count INTEGER NOT NULL,
            source_experience_ids_json TEXT NOT NULL,
            disabled_reason TEXT,
            reset_at TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            UNIQUE (owner_id, profile_key),
            CHECK (kind IN ('PREFERENCE', 'RISK', 'WORKSPACE')),
            CHECK (scope IN ('USER', 'WORKSPACE')),
            CHECK (state IN ('CANDIDATE', 'ACTIVE', 'DISABLED', 'RESET')),
            CHECK (confidence >= 0 AND confidence <= 100),
            CHECK (stable_evidence_count >= 1),
            CHECK (
                (scope = 'USER' AND workspace_id IS NULL) OR
                (scope = 'WORKSPACE' AND workspace_id IS NOT NULL)
            )
        );
        "#,
    )
    .execute(pool)
    .await?;
    ensure_profile_facts_owner_isolation(pool).await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS provider_profiles (
            profile_id TEXT PRIMARY KEY,
            profile_name TEXT NOT NULL UNIQUE,
            provider TEXT NOT NULL,
            api_format TEXT NOT NULL,
            auth_source TEXT NOT NULL,
            credential_ref TEXT,
            base_url TEXT,
            base_url_host_summary TEXT,
            api_version TEXT,
            default_model TEXT NOT NULL,
            active_model TEXT NOT NULL,
            allowed_models_json TEXT NOT NULL,
            tool_calls_state TEXT NOT NULL,
            tool_calls_unsupported_reason TEXT,
            streaming_state TEXT NOT NULL,
            streaming_unsupported_reason TEXT,
            max_context_units INTEGER NOT NULL,
            auto_compact_threshold INTEGER NOT NULL,
            readiness_state TEXT NOT NULL,
            trust_policy_ref TEXT,
            is_active INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;
    ensure_column(pool, "provider_profiles", "api_version", "TEXT").await?;
    ensure_column(
        pool,
        "provider_profiles",
        "revision",
        "INTEGER NOT NULL DEFAULT 1",
    )
    .await?;
    ensure_column(pool, "provider_profiles", "secret_hint", "TEXT").await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS workbench_zenkb_config (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            revision INTEGER NOT NULL DEFAULT 1,
            enabled INTEGER NOT NULL DEFAULT 0,
            base_url TEXT NOT NULL DEFAULT '',
            auth_mode TEXT NOT NULL DEFAULT 'bearer_env',
            api_key_env TEXT,
            secret_hint TEXT,
            default_kb_ids_json TEXT NOT NULL DEFAULT '[]',
            retrieval_json TEXT NOT NULL DEFAULT '{}',
            expected_instance_id TEXT,
            allowed_addresses_json TEXT NOT NULL DEFAULT '[]',
            trust_policy_ref TEXT,
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS workbench_web_search_config (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            revision INTEGER NOT NULL DEFAULT 1,
            enabled INTEGER NOT NULL DEFAULT 0,
            provider TEXT NOT NULL DEFAULT 'tavily',
            endpoint TEXT NOT NULL DEFAULT 'https://api.tavily.com',
            api_key_env TEXT,
            secret_hint TEXT,
            max_results INTEGER NOT NULL DEFAULT 5,
            safe_search TEXT NOT NULL DEFAULT 'moderate',
            allowed_domains_json TEXT NOT NULL DEFAULT '[]',
            blocked_domains_json TEXT NOT NULL DEFAULT '[]',
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS workbench_skills_config (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            revision INTEGER NOT NULL DEFAULT 1,
            extra_dirs_json TEXT NOT NULL DEFAULT '[]',
            auto_refresh_catalog INTEGER NOT NULL DEFAULT 1,
            default_workspace_skills_json TEXT NOT NULL DEFAULT '[]',
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS workbench_mcp_config_revisions (
            server_id TEXT PRIMARY KEY,
            revision INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS external_source_trust_policies (
            policy_id TEXT PRIMARY KEY,
            source_kind TEXT NOT NULL,
            source_id TEXT NOT NULL,
            allowed_credential_scopes_json TEXT NOT NULL,
            allowed_tool_permission_levels_json TEXT NOT NULL,
            allowed_transports_json TEXT NOT NULL,
            allow_network_egress INTEGER NOT NULL,
            allow_local_process INTEGER NOT NULL,
            secret_injection_mode TEXT NOT NULL,
            diagnostics_visibility TEXT NOT NULL,
            approval_requirement_override TEXT,
            redaction_policy_ref TEXT,
            readiness_state TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            UNIQUE(source_kind, source_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS provider_check_evidence (
          id TEXT PRIMARY KEY,
          provider TEXT NOT NULL,
          provider_family TEXT NOT NULL,
          profile_name TEXT NOT NULL,
          profile_id TEXT NOT NULL,
          active_model TEXT NOT NULL,
          api_format TEXT NOT NULL,
          api_version TEXT,
          base_url_host_summary TEXT,
          transport TEXT NOT NULL,
          credential_ref TEXT,
          trust_state TEXT NOT NULL,
          endpoint_posture TEXT NOT NULL,
          redaction_marker TEXT NOT NULL,
          checked_at TEXT NOT NULL,
          status TEXT NOT NULL,
          reason_code TEXT NOT NULL,
          message TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_provider_check_evidence_latest
        ON provider_check_evidence(profile_name, checked_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS knowledge_check_evidence (
            backend_id TEXT PRIMARY KEY,
            state TEXT NOT NULL,
            reason_code TEXT NOT NULL,
            inspected_count INTEGER NOT NULL,
            readable_count INTEGER NOT NULL,
            failure_count INTEGER NOT NULL,
            latency_bucket TEXT NOT NULL,
            checked_at_unix_nanos INTEGER NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS hook_definitions (
            hook_id TEXT PRIMARY KEY,
            hook_name TEXT NOT NULL UNIQUE,
            source_kind TEXT NOT NULL,
            source_id TEXT NOT NULL,
            lifecycle_events_json TEXT NOT NULL,
            action_kind TEXT NOT NULL,
            state TEXT NOT NULL,
            trust_state TEXT NOT NULL,
            trust_policy_ref TEXT,
            credential_refs_json TEXT NOT NULL,
            blocked_reason TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_hook_definitions_state
        ON hook_definitions(state);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_hook_definitions_source
        ON hook_definitions(source_kind, source_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_hook_definitions_action_kind
        ON hook_definitions(action_kind);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS hook_audit_events (
            audit_event_id TEXT PRIMARY KEY,
            hook_id TEXT NOT NULL,
            hook_name TEXT NOT NULL,
            lifecycle_event TEXT NOT NULL,
            source_kind TEXT NOT NULL,
            source_id TEXT NOT NULL,
            action_kind TEXT NOT NULL,
            state TEXT NOT NULL,
            trust_state TEXT NOT NULL,
            trust_policy_ref TEXT,
            matched INTEGER NOT NULL,
            blocked_reason TEXT,
            credential_ref_summaries_json TEXT NOT NULL,
            redaction_marker TEXT NOT NULL,
            side_effects_json TEXT NOT NULL,
            evidence_bytes INTEGER NOT NULL,
            observed_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_hook_audit_events_lifecycle_observed
        ON hook_audit_events(lifecycle_event, observed_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_hook_audit_events_name_observed
        ON hook_audit_events(hook_name, observed_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE UNIQUE INDEX IF NOT EXISTS idx_provider_profiles_single_active
        ON provider_profiles(is_active)
        WHERE is_active = 1;
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS skill_candidates (
            skill_candidate_id TEXT PRIMARY KEY,
            dedupe_key TEXT NOT NULL UNIQUE,
            title TEXT NOT NULL,
            rationale TEXT NOT NULL,
            proposed_blocks_json TEXT NOT NULL,
            source_links_json TEXT NOT NULL,
            risk_label TEXT NOT NULL,
            state TEXT NOT NULL,
            confidence INTEGER NOT NULL,
            review_decision_json TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            CHECK (risk_label IN ('LOW', 'MEDIUM', 'HIGH')),
            CHECK (state IN ('PROPOSED', 'NEEDS_REVIEW', 'ACCEPTED', 'REJECTED', 'ARCHIVED')),
            CHECK (confidence >= 0 AND confidence <= 100)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS skill_package_states (
            workspace_id TEXT NOT NULL,
            skill_name TEXT NOT NULL,
            runtime_state TEXT NOT NULL CHECK(runtime_state IN ('enabled', 'disabled')),
            disabled_reason TEXT,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (workspace_id, skill_name)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_skill_package_states_disabled
        ON skill_package_states(workspace_id, runtime_state);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS skill_attachment_proposals (
            proposal_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            stable_skill_name TEXT NOT NULL,
            content_identity_json TEXT NOT NULL,
            content_identity_digest TEXT NOT NULL,
            attachment_decision_digest TEXT NOT NULL,
            budget_projection_json TEXT NOT NULL,
            reason_codes_json TEXT NOT NULL,
            status TEXT NOT NULL,
            created_at TEXT NOT NULL,
            expires_at TEXT NOT NULL,
            resolved_at TEXT,
            resolution_source TEXT,
            UNIQUE(proposal_id, session_id),
            FOREIGN KEY(session_id) REFERENCES sessions(session_id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_skill_attachment_proposals_session_status_expiry
        ON skill_attachment_proposals(session_id, status, expires_at, proposal_id);

        CREATE INDEX IF NOT EXISTS idx_skill_attachment_proposals_session_skill_status
        ON skill_attachment_proposals(session_id, stable_skill_name, status, created_at, proposal_id);

        CREATE INDEX IF NOT EXISTS idx_skill_attachment_proposals_status_expires
        ON skill_attachment_proposals(status, expires_at);

        CREATE INDEX IF NOT EXISTS idx_skill_attachment_proposals_status_resolved
        ON skill_attachment_proposals(status, resolved_at);

        CREATE UNIQUE INDEX IF NOT EXISTS idx_skill_attachment_proposals_pending_binding
        ON skill_attachment_proposals(
            session_id, stable_skill_name, content_identity_digest, attachment_decision_digest
        )
        WHERE status = 'pending';

        CREATE TABLE IF NOT EXISTS session_skill_states (
            session_id TEXT PRIMARY KEY,
            revision INTEGER NOT NULL CHECK(revision >= 0),
            updated_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS session_skill_attachments (
            session_id TEXT NOT NULL,
            stable_skill_name TEXT NOT NULL,
            content_identity_json TEXT NOT NULL,
            content_identity_digest TEXT NOT NULL,
            proposal_id TEXT,
            attached_by TEXT NOT NULL,
            attached_at TEXT NOT NULL,
            PRIMARY KEY(session_id, stable_skill_name),
            FOREIGN KEY(session_id) REFERENCES session_skill_states(session_id) ON DELETE CASCADE,
            FOREIGN KEY(proposal_id, session_id)
                REFERENCES skill_attachment_proposals(proposal_id, session_id)
        );

        CREATE INDEX IF NOT EXISTS idx_session_skill_attachments_session_proposal
        ON session_skill_attachments(session_id, proposal_id);
        "#,
    )
    .execute(pool)
    .await?;

    ensure_column(pool, "session_skill_states", "active_stage", "TEXT").await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS mcp_server_state_overrides (
            workspace_id TEXT NOT NULL,
            server_id TEXT NOT NULL,
            enabled INTEGER NOT NULL,
            disabled_reason TEXT,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (workspace_id, server_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS mcp_oauth_authorizations (
            workspace_id TEXT NOT NULL,
            server_id TEXT NOT NULL,
            issuer TEXT NOT NULL,
            client_id TEXT NOT NULL,
            scopes_json TEXT NOT NULL,
            audience TEXT,
            config_digest TEXT NOT NULL,
            metadata_digest TEXT NOT NULL,
            state TEXT NOT NULL,
            created_at TEXT NOT NULL,
            expires_at TEXT,
            reason_code TEXT,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (workspace_id, server_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_mcp_oauth_authorizations_binding
        ON mcp_oauth_authorizations(
            workspace_id,
            server_id,
            config_digest,
            metadata_digest
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS mcp_oauth_metadata (
            workspace_id TEXT NOT NULL,
            server_id TEXT NOT NULL,
            issuer TEXT NOT NULL,
            client_id TEXT NOT NULL,
            scopes_json TEXT NOT NULL,
            audience TEXT,
            resource TEXT,
            config_digest TEXT NOT NULL,
            metadata_digest TEXT NOT NULL,
            authorization_endpoint TEXT NOT NULL,
            device_authorization_endpoint TEXT NOT NULL,
            token_endpoint TEXT NOT NULL,
            revocation_endpoint TEXT,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (workspace_id, server_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_mcp_oauth_metadata_binding
        ON mcp_oauth_metadata(
            workspace_id,
            server_id,
            issuer,
            client_id,
            config_digest,
            metadata_digest
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS mcp_oauth_authorization_jobs (
            job_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            server_id TEXT NOT NULL,
            issuer TEXT NOT NULL,
            client_id TEXT NOT NULL,
            scopes_json TEXT NOT NULL,
            audience TEXT,
            config_digest TEXT NOT NULL,
            metadata_digest TEXT NOT NULL,
            state TEXT NOT NULL,
            verification_uri TEXT NOT NULL,
            expires_at TEXT NOT NULL,
            poll_interval_secs INTEGER NOT NULL,
            reason_code TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_mcp_oauth_authorization_jobs_current
        ON mcp_oauth_authorization_jobs(workspace_id, server_id, state, updated_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS mcp_oauth_pkce_authorization_jobs (
            job_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            server_id TEXT NOT NULL,
            issuer TEXT NOT NULL,
            client_id TEXT NOT NULL,
            scopes_json TEXT NOT NULL,
            audience TEXT,
            config_digest TEXT NOT NULL,
            metadata_digest TEXT NOT NULL,
            state TEXT NOT NULL,
            redirect_uri TEXT NOT NULL,
            callback_address TEXT NOT NULL,
            state_digest TEXT NOT NULL,
            nonce_digest TEXT NOT NULL,
            code_challenge_digest TEXT NOT NULL,
            expires_at TEXT NOT NULL,
            reason_code TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_mcp_oauth_pkce_authorization_jobs_current
        ON mcp_oauth_pkce_authorization_jobs(workspace_id, server_id, state, updated_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS mcp_server_check_evidence (
            evidence_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            server_id TEXT NOT NULL,
            config_digest TEXT NOT NULL,
            runtime_state TEXT NOT NULL,
            reason_code TEXT NOT NULL,
            message TEXT NOT NULL,
            credential_refs_json TEXT NOT NULL,
            trust_state TEXT,
            startup_result TEXT NOT NULL,
            timeout_ms INTEGER NOT NULL,
            tool_count INTEGER NOT NULL,
            resource_count INTEGER NOT NULL,
            degraded_resource_count INTEGER NOT NULL,
            degraded_tool_count INTEGER NOT NULL,
            transport TEXT NOT NULL DEFAULT 'stdio',
            endpoint_summary TEXT,
            network_egress_posture TEXT NOT NULL DEFAULT 'not_required',
            tls_policy TEXT NOT NULL DEFAULT 'not_applicable',
            response_byte_bound INTEGER NOT NULL DEFAULT 0,
            transport_error_category TEXT,
            redaction_marker TEXT NOT NULL,
            checked_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;
    ensure_column(
        pool,
        "mcp_server_check_evidence",
        "transport",
        "TEXT NOT NULL DEFAULT 'stdio'",
    )
    .await?;
    ensure_column(
        pool,
        "mcp_server_check_evidence",
        "endpoint_summary",
        "TEXT",
    )
    .await?;
    ensure_column(
        pool,
        "mcp_server_check_evidence",
        "network_egress_posture",
        "TEXT NOT NULL DEFAULT 'not_required'",
    )
    .await?;
    ensure_column(
        pool,
        "mcp_server_check_evidence",
        "tls_policy",
        "TEXT NOT NULL DEFAULT 'not_applicable'",
    )
    .await?;
    ensure_column(
        pool,
        "mcp_server_check_evidence",
        "response_byte_bound",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(
        pool,
        "mcp_server_check_evidence",
        "transport_error_category",
        "TEXT",
    )
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_mcp_server_check_evidence_latest
        ON mcp_server_check_evidence(workspace_id, server_id, checked_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS mcp_catalog_snapshots (
            workspace_id TEXT NOT NULL,
            server_id TEXT NOT NULL,
            config_digest TEXT NOT NULL,
            policy_revision TEXT NOT NULL,
            tools_json TEXT NOT NULL,
            resources_json TEXT NOT NULL,
            tool_count INTEGER NOT NULL,
            resource_count INTEGER NOT NULL,
            degraded_tool_count INTEGER NOT NULL,
            degraded_resource_count INTEGER NOT NULL,
            captured_at TEXT NOT NULL,
            PRIMARY KEY (workspace_id, server_id, config_digest, policy_revision)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_mcp_catalog_snapshots_server
        ON mcp_catalog_snapshots(workspace_id, server_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS executable_source_lifecycle_evidence (
            evidence_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            source_kind TEXT NOT NULL,
            source_id TEXT NOT NULL,
            tool_names_json TEXT NOT NULL,
            action TEXT NOT NULL,
            previous_state TEXT NOT NULL,
            next_state TEXT NOT NULL,
            reason_code TEXT NOT NULL,
            reason TEXT NOT NULL,
            operator_intent_id TEXT,
            trust_state TEXT,
            credential_refs_json TEXT NOT NULL,
            manifest_digest TEXT NOT NULL,
            tool_metadata_digest TEXT NOT NULL,
            rollback_posture TEXT NOT NULL,
            next_action TEXT,
            recorded_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_executable_source_lifecycle_latest
        ON executable_source_lifecycle_evidence(workspace_id, source_kind, source_id, recorded_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS skill_registry_entries (
            skill_registry_entry_id TEXT PRIMARY KEY,
            stable_name TEXT NOT NULL UNIQUE,
            display_name TEXT NOT NULL,
            description TEXT NOT NULL,
            state TEXT NOT NULL,
            active_version_id TEXT,
            source_candidate_id TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            CHECK (state IN ('ACTIVE', 'DISABLED', 'RETIRED'))
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS skill_versions (
            skill_version_id TEXT PRIMARY KEY,
            skill_registry_entry_id TEXT NOT NULL,
            version INTEGER NOT NULL,
            source_candidate_id TEXT,
            content_hash TEXT NOT NULL,
            context_blocks_json TEXT NOT NULL,
            rollout_state TEXT NOT NULL,
            rollback_target_version_id TEXT,
            operator_note TEXT NOT NULL,
            filesystem_provenance_kind TEXT,
            filesystem_package_name TEXT,
            filesystem_package_version TEXT,
            filesystem_package_path TEXT,
            filesystem_operator_note TEXT,
            filesystem_recorded_at TEXT,
            usage_count INTEGER NOT NULL DEFAULT 0,
            successful_usage_count INTEGER NOT NULL DEFAULT 0,
            failed_usage_count INTEGER NOT NULL DEFAULT 0,
            operator_correction_count INTEGER NOT NULL DEFAULT 0,
            latest_outcome TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(skill_registry_entry_id) REFERENCES skill_registry_entries(skill_registry_entry_id),
            UNIQUE(skill_registry_entry_id, version),
            CHECK (version >= 1),
            CHECK (rollout_state IN ('INACTIVE', 'ACTIVE', 'ROLLED_BACK')),
            CHECK (usage_count >= 0),
            CHECK (successful_usage_count >= 0),
            CHECK (failed_usage_count >= 0),
            CHECK (operator_correction_count >= 0)
        );
        "#,
    )
    .execute(pool)
    .await?;
    ensure_column(pool, "skill_versions", "filesystem_provenance_kind", "TEXT").await?;
    ensure_column(pool, "skill_versions", "filesystem_package_name", "TEXT").await?;
    ensure_column(pool, "skill_versions", "filesystem_package_version", "TEXT").await?;
    ensure_column(pool, "skill_versions", "filesystem_package_path", "TEXT").await?;
    ensure_column(pool, "skill_versions", "filesystem_operator_note", "TEXT").await?;
    ensure_column(pool, "skill_versions", "filesystem_recorded_at", "TEXT").await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS skill_effectiveness_aggregates (
            workspace_id TEXT NOT NULL,
            stable_skill_name TEXT NOT NULL,
            lifecycle_version_id TEXT NOT NULL DEFAULT '',
            recommended_count INTEGER NOT NULL DEFAULT 0 CHECK (recommended_count >= 0),
            selected_count INTEGER NOT NULL DEFAULT 0 CHECK (selected_count >= 0),
            attached_count INTEGER NOT NULL DEFAULT 0 CHECK (attached_count >= 0),
            succeeded_outcome_count INTEGER NOT NULL DEFAULT 0 CHECK (succeeded_outcome_count >= 0),
            failed_outcome_count INTEGER NOT NULL DEFAULT 0 CHECK (failed_outcome_count >= 0),
            helpful_count INTEGER NOT NULL DEFAULT 0 CHECK (helpful_count >= 0),
            unhelpful_count INTEGER NOT NULL DEFAULT 0 CHECK (unhelpful_count >= 0),
            needs_review_count INTEGER NOT NULL DEFAULT 0 CHECK (needs_review_count >= 0),
            updated_at TEXT NOT NULL,
            PRIMARY KEY (workspace_id, stable_skill_name, lifecycle_version_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS skill_effectiveness_reason_counts (
            workspace_id TEXT NOT NULL,
            stable_skill_name TEXT NOT NULL,
            lifecycle_version_id TEXT NOT NULL DEFAULT '',
            reason_code TEXT NOT NULL,
            count INTEGER NOT NULL DEFAULT 0 CHECK (count >= 0),
            PRIMARY KEY (workspace_id, stable_skill_name, lifecycle_version_id, reason_code),
            FOREIGN KEY(workspace_id, stable_skill_name, lifecycle_version_id)
                REFERENCES skill_effectiveness_aggregates(workspace_id, stable_skill_name, lifecycle_version_id)
                ON DELETE CASCADE
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS skill_effectiveness_evidence (
            evidence_sequence INTEGER PRIMARY KEY AUTOINCREMENT,
            workspace_id TEXT NOT NULL,
            stable_skill_name TEXT NOT NULL,
            lifecycle_version_id TEXT NOT NULL DEFAULT '',
            polarity TEXT NOT NULL CHECK (polarity IN ('POSITIVE', 'NEGATIVE')),
            occurred_at TEXT NOT NULL,
            signal_kind TEXT NOT NULL,
            reason_code TEXT,
            session_id TEXT,
            task_id TEXT,
            FOREIGN KEY(workspace_id, stable_skill_name, lifecycle_version_id)
                REFERENCES skill_effectiveness_aggregates(workspace_id, stable_skill_name, lifecycle_version_id)
                ON DELETE CASCADE
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_skill_effectiveness_evidence_trim
        ON skill_effectiveness_evidence(
            workspace_id,
            stable_skill_name,
            lifecycle_version_id,
            polarity,
            evidence_sequence DESC
        );

        CREATE INDEX IF NOT EXISTS idx_skill_effectiveness_evidence_order
        ON skill_effectiveness_evidence(
            workspace_id,
            stable_skill_name,
            lifecycle_version_id,
            polarity,
            occurred_at DESC,
            evidence_sequence DESC
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS skill_effectiveness_idempotency_keys (
            accepted_sequence INTEGER PRIMARY KEY AUTOINCREMENT,
            workspace_id TEXT NOT NULL,
            stable_skill_name TEXT NOT NULL,
            idempotency_key TEXT NOT NULL,
            accepted_at TEXT NOT NULL,
            UNIQUE(workspace_id, stable_skill_name, idempotency_key)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_skill_effectiveness_idempotency_trim
        ON skill_effectiveness_idempotency_keys(
            workspace_id,
            stable_skill_name,
            accepted_sequence DESC
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS tool_calls (
            tool_call_id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            tool_name TEXT NOT NULL,
            input_json TEXT NOT NULL,
            lifecycle_state TEXT NOT NULL,
            output_json TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(task_id) REFERENCES tasks(task_id),
            FOREIGN KEY(session_id) REFERENCES sessions(session_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS approval_requests (
            approval_request_id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            requested_action TEXT NOT NULL,
            reason TEXT NOT NULL,
            approval_state TEXT NOT NULL,
            resolution_note TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            resolved_at TEXT,
            FOREIGN KEY(task_id) REFERENCES tasks(task_id),
            FOREIGN KEY(session_id) REFERENCES sessions(session_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    ensure_column(pool, "approval_requests", "safety_context_json", "TEXT").await?;
    ensure_column(pool, "approval_requests", "approval_pattern_key", "TEXT").await?;
    ensure_column(pool, "approval_requests", "operator_explanation", "TEXT").await?;
    ensure_column(pool, "approval_requests", "tool_call_id", "TEXT").await?;
    ensure_column(pool, "approval_requests", "approval_source", "TEXT").await?;
    ensure_column(pool, "approval_requests", "expires_at", "TEXT").await?;
    ensure_column(
        pool,
        "approval_requests",
        "mcp_approval_binding_digest",
        "TEXT",
    )
    .await?;
    ensure_column(pool, "approval_requests", "mcp_approval_expires_at", "TEXT").await?;
    ensure_column(
        pool,
        "approval_requests",
        "mcp_approval_consumed_at",
        "TEXT",
    )
    .await?;
    ensure_column(
        pool,
        "approval_requests",
        "mcp_mutation",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS mcp_registry_candidates (
            candidate_id TEXT PRIMARY KEY,
            registry_id TEXT NOT NULL,
            server_package_id TEXT NOT NULL,
            version TEXT NOT NULL,
            manifest_digest TEXT NOT NULL,
            artifact_digest TEXT,
            publisher_key_id TEXT NOT NULL,
            registry_key_id TEXT NOT NULL,
            state TEXT NOT NULL,
            redacted_metadata_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;
    sqlx::query(
        r#"
        CREATE UNIQUE INDEX IF NOT EXISTS idx_mcp_registry_candidates_identity_v2
        ON mcp_registry_candidates(
            registry_id, server_package_id, version, manifest_digest, artifact_digest, publisher_key_id
        );
        "#,
    )
    .execute(pool)
    .await?;
    sqlx::query("DROP INDEX IF EXISTS idx_mcp_registry_candidates_identity")
        .execute(pool)
        .await?;
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS mcp_registry_drafts (
            draft_digest TEXT PRIMARY KEY,
            candidate_id TEXT NOT NULL,
            state TEXT NOT NULL,
            redacted_draft_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            expires_at TEXT,
            FOREIGN KEY(candidate_id) REFERENCES mcp_registry_candidates(candidate_id)
        );
        "#,
    )
    .execute(pool)
    .await?;
    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_mcp_registry_drafts_candidate
        ON mcp_registry_drafts(candidate_id);
        "#,
    )
    .execute(pool)
    .await?;
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS mcp_workspace_config_revisions (
            workspace_id TEXT PRIMARY KEY,
            revision TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS mcp_tool_grants (
            server_id TEXT NOT NULL,
            normalized_tool_name TEXT NOT NULL,
            grant_json TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            PRIMARY KEY(server_id, normalized_tool_name)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS budget_charges (
            budget_charge_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            task_id TEXT NOT NULL,
            tool_name TEXT NOT NULL,
            tool_units INTEGER NOT NULL,
            created_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id),
            FOREIGN KEY(task_id) REFERENCES tasks(task_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS gateway_session_bindings (
            binding_id TEXT PRIMARY KEY,
            gateway_name TEXT NOT NULL,
            external_thread_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id),
            UNIQUE(gateway_name, external_thread_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS background_jobs (
            background_job_id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            job_type TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            due_at TEXT NOT NULL,
            lifecycle_state TEXT NOT NULL,
            output_json TEXT,
            last_error TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            started_at TEXT,
            finished_at TEXT,
            execution_state TEXT NOT NULL DEFAULT 'READY',
            attempt_count INTEGER NOT NULL DEFAULT 0,
            max_attempts INTEGER NOT NULL DEFAULT 3,
            next_attempt_at TEXT,
            claimed_by TEXT,
            lease_expires_at TEXT,
            last_heartbeat_at TEXT,
            fencing_token INTEGER NOT NULL DEFAULT 0,
            execution_timeout_at TEXT,
            last_error_code TEXT,
            failure_class TEXT,
            dead_lettered_at TEXT,
            recovery_note TEXT,
            FOREIGN KEY(task_id) REFERENCES tasks(task_id),
            FOREIGN KEY(session_id) REFERENCES sessions(session_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    ensure_column(
        pool,
        "background_jobs",
        "execution_state",
        "TEXT NOT NULL DEFAULT 'READY'",
    )
    .await?;
    ensure_column(
        pool,
        "background_jobs",
        "attempt_count",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(
        pool,
        "background_jobs",
        "max_attempts",
        "INTEGER NOT NULL DEFAULT 3",
    )
    .await?;
    ensure_column(pool, "background_jobs", "next_attempt_at", "TEXT").await?;
    ensure_column(pool, "background_jobs", "claimed_by", "TEXT").await?;
    ensure_column(pool, "background_jobs", "lease_expires_at", "TEXT").await?;
    ensure_column(pool, "background_jobs", "last_heartbeat_at", "TEXT").await?;
    ensure_column(
        pool,
        "background_jobs",
        "fencing_token",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(pool, "background_jobs", "execution_timeout_at", "TEXT").await?;
    ensure_column(pool, "background_jobs", "last_error_code", "TEXT").await?;
    ensure_column(pool, "background_jobs", "failure_class", "TEXT").await?;
    ensure_column(pool, "background_jobs", "dead_lettered_at", "TEXT").await?;
    ensure_column(pool, "background_jobs", "recovery_note", "TEXT").await?;

    sqlx::query(
        r#"
        UPDATE background_jobs
        SET execution_state = 'RECOVERY_REQUIRED',
            recovery_note = 'scheduler.recovery.legacy_running_without_lease'
        WHERE lifecycle_state = 'RUNNING'
          AND execution_state = 'READY'
          AND claimed_by IS NULL
          AND fencing_token = 0;

        UPDATE background_jobs SET execution_state = 'SUCCEEDED'
        WHERE lifecycle_state = 'SUCCEEDED' AND execution_state = 'READY';

        UPDATE background_jobs
        SET execution_state = 'DEAD_LETTERED',
            dead_lettered_at = COALESCE(dead_lettered_at, finished_at)
        WHERE lifecycle_state = 'FAILED' AND execution_state = 'READY';

        UPDATE background_jobs SET execution_state = 'CANCELED'
        WHERE lifecycle_state = 'CANCELED' AND execution_state = 'READY';
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS channels (
            channel_id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            adapter_id TEXT NOT NULL UNIQUE,
            state TEXT NOT NULL,
            risk_class TEXT NOT NULL,
            capabilities_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            CHECK (kind IN ('FEISHU', 'EMAIL')),
            CHECK (state IN ('DISABLED', 'ENABLED')),
            CHECK (risk_class IN ('TEAM_COLLABORATION', 'ASYNC_PERSONAL'))
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS channel_identity_bindings (
            identity_binding_id TEXT PRIMARY KEY,
            channel_id TEXT NOT NULL,
            external_user_id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            state TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(channel_id) REFERENCES channels(channel_id),
            UNIQUE(channel_id, external_user_id),
            CHECK (state IN ('UNBOUND', 'REVIEW_NEEDED', 'ACTIVE', 'REJECTED', 'RESET'))
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS channel_thread_bindings (
            thread_binding_id TEXT PRIMARY KEY,
            channel_id TEXT NOT NULL,
            external_thread_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            state TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(channel_id) REFERENCES channels(channel_id),
            FOREIGN KEY(session_id) REFERENCES sessions(session_id),
            UNIQUE(channel_id, external_thread_id),
            CHECK (state IN ('UNBOUND', 'REVIEW_NEEDED', 'ACTIVE', 'REJECTED', 'RESET', 'CLOSED'))
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS channel_ingress_events (
            ingress_event_id TEXT PRIMARY KEY,
            channel_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            external_message_id TEXT NOT NULL,
            external_thread_id TEXT NOT NULL,
            external_user_id TEXT NOT NULL,
            text TEXT NOT NULL,
            attachments_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            FOREIGN KEY(channel_id) REFERENCES channels(channel_id),
            UNIQUE(channel_id, external_message_id),
            CHECK (kind IN ('MESSAGE_RECEIVED'))
        );
        "#,
    )
    .execute(pool)
    .await?;

    ensure_column(
        pool,
        "channel_ingress_events",
        "cursor",
        "TEXT NOT NULL DEFAULT ''",
    )
    .await?;
    ensure_column(
        pool,
        "channel_ingress_events",
        "payload_hash",
        "TEXT NOT NULL DEFAULT ''",
    )
    .await?;
    ensure_column(pool, "channel_ingress_events", "received_at", "TEXT").await?;
    ensure_column(pool, "channel_ingress_events", "normalized_at", "TEXT").await?;
    ensure_column(pool, "channel_ingress_events", "duplicate_reason", "TEXT").await?;
    ensure_column(
        pool,
        "channel_ingress_events",
        "out_of_order_reason",
        "TEXT",
    )
    .await?;
    ensure_column(
        pool,
        "channel_ingress_events",
        "attachment_skipped_reason",
        "TEXT",
    )
    .await?;
    ensure_column(
        pool,
        "channel_ingress_events",
        "binding_decision_id",
        "TEXT",
    )
    .await?;
    ensure_column(pool, "channel_ingress_events", "degraded_marker", "TEXT").await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS channel_egress_events (
            egress_event_id TEXT PRIMARY KEY,
            channel_id TEXT NOT NULL,
            thread_binding_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            body_text TEXT NOT NULL,
            created_at TEXT NOT NULL,
            FOREIGN KEY(channel_id) REFERENCES channels(channel_id),
            FOREIGN KEY(thread_binding_id) REFERENCES channel_thread_bindings(thread_binding_id),
            CHECK (kind IN ('ASSISTANT_RESPONSE'))
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS channel_binding_decisions (
            binding_decision_id TEXT PRIMARY KEY,
            channel_id TEXT NOT NULL,
            external_user_id TEXT NOT NULL,
            external_thread_id TEXT NOT NULL,
            identity_binding_id TEXT,
            thread_binding_id TEXT,
            decision_kind TEXT NOT NULL,
            reason TEXT NOT NULL,
            operator_id TEXT NOT NULL,
            created_at TEXT NOT NULL,
            FOREIGN KEY(channel_id) REFERENCES channels(channel_id),
            CHECK (decision_kind IN ('OBSERVED', 'APPROVED', 'REJECTED', 'RESET', 'REBOUND'))
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS channel_ingress_diagnostics (
            ingress_diagnostic_id TEXT PRIMARY KEY,
            channel_id TEXT NOT NULL,
            external_message_id TEXT NOT NULL,
            external_thread_id TEXT NOT NULL,
            external_user_id TEXT NOT NULL,
            cursor TEXT NOT NULL,
            payload_hash TEXT NOT NULL,
            received_at TEXT NOT NULL,
            normalized_at TEXT NOT NULL,
            duplicate_reason TEXT,
            out_of_order_reason TEXT,
            attachment_skipped_reason TEXT,
            binding_decision_id TEXT,
            degraded_marker TEXT,
            created_at TEXT NOT NULL,
            FOREIGN KEY(channel_id) REFERENCES channels(channel_id),
            FOREIGN KEY(binding_decision_id) REFERENCES channel_binding_decisions(binding_decision_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS channel_delivery_attempts (
            delivery_attempt_id TEXT PRIMARY KEY,
            egress_event_id TEXT NOT NULL,
            state TEXT NOT NULL,
            details TEXT NOT NULL,
            retry_count INTEGER NOT NULL DEFAULT 0,
            max_attempts INTEGER NOT NULL DEFAULT 3,
            next_attempt_at TEXT,
            last_error TEXT,
            terminal_reason TEXT,
            adapter_payload_hash TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(egress_event_id) REFERENCES channel_egress_events(egress_event_id),
            CHECK (state IN ('QUEUED', 'IN_PROGRESS', 'SENT', 'RETRY_SCHEDULED', 'DEGRADED', 'FAILED', 'CANCELED'))
        );
        "#,
    )
    .execute(pool)
    .await?;
    ensure_column(
        pool,
        "channel_delivery_attempts",
        "retry_count",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;

    ensure_column(pool, "channel_ingress_events", "channel_trace_id", "TEXT").await?;
    ensure_column(pool, "channel_egress_events", "channel_trace_id", "TEXT").await?;
    ensure_column(
        pool,
        "channel_egress_events",
        "delivery_purpose",
        "TEXT NOT NULL DEFAULT 'task_completion_reply'",
    )
    .await?;
    ensure_column(
        pool,
        "channel_egress_events",
        "delivery_reference_id",
        "TEXT",
    )
    .await?;
    ensure_column(pool, "channel_egress_events", "source_workspace_id", "TEXT").await?;
    ensure_column(pool, "channel_egress_events", "source_reference_id", "TEXT").await?;
    ensure_column(
        pool,
        "channel_egress_events",
        "scheduler_allowed",
        "INTEGER",
    )
    .await?;
    ensure_column(pool, "channel_egress_events", "autonomy_allowed", "INTEGER").await?;
    ensure_column(
        pool,
        "channel_egress_events",
        "delegation_allowed",
        "INTEGER",
    )
    .await?;
    ensure_column(
        pool,
        "channels",
        "pairing_enabled",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(
        pool,
        "channels",
        "pairing_ttl_seconds",
        "INTEGER NOT NULL DEFAULT 600",
    )
    .await?;
    ensure_column(
        pool,
        "channels",
        "pairing_max_attempts",
        "INTEGER NOT NULL DEFAULT 5",
    )
    .await?;
    ensure_column(pool, "channels", "pairing_key_ref", "TEXT").await?;
    ensure_column(
        pool,
        "channels",
        "im_controls_enabled",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(
        pool,
        "channel_binding_decisions",
        "decision_kind_detail",
        "TEXT",
    )
    .await?;
    ensure_column(
        pool,
        "channel_binding_decisions",
        "channel_trace_id",
        "TEXT",
    )
    .await?;
    ensure_column(
        pool,
        "channel_ingress_diagnostics",
        "channel_trace_id",
        "TEXT",
    )
    .await?;
    ensure_column(pool, "channel_ingress_diagnostics", "command_kind", "TEXT").await?;
    ensure_column(
        pool,
        "channel_ingress_diagnostics",
        "command_outcome",
        "TEXT",
    )
    .await?;
    ensure_column(
        pool,
        "channel_delivery_attempts",
        "channel_trace_id",
        "TEXT",
    )
    .await?;
    ensure_column(
        pool,
        "channel_delivery_attempts",
        "provider_message_id_summary",
        "TEXT",
    )
    .await?;
    ensure_column(
        pool,
        "channel_delivery_attempts",
        "governance_decision",
        "TEXT",
    )
    .await?;
    ensure_column(
        pool,
        "channel_delivery_attempts",
        "governance_reason_code",
        "TEXT",
    )
    .await?;
    ensure_column(
        pool,
        "channel_delivery_attempts",
        "next_eligible_at",
        "TEXT",
    )
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS channel_traces (
            channel_trace_id TEXT PRIMARY KEY,
            channel_id TEXT NOT NULL,
            external_message_id TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(channel_id) REFERENCES channels(channel_id),
            UNIQUE(channel_id, external_message_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS channel_pairing_challenges (
            pairing_challenge_id TEXT PRIMARY KEY,
            channel_trace_id TEXT NOT NULL,
            channel_id TEXT NOT NULL,
            external_user_id TEXT NOT NULL,
            external_thread_id TEXT NOT NULL,
            identity_binding_id TEXT,
            thread_binding_id TEXT,
            code_digest TEXT NOT NULL,
            code_derivation_key_ref TEXT NOT NULL,
            state TEXT NOT NULL,
            attempt_count INTEGER NOT NULL,
            max_attempts INTEGER NOT NULL,
            expires_at TEXT NOT NULL,
            created_at TEXT NOT NULL,
            consumed_at TEXT,
            FOREIGN KEY(channel_trace_id) REFERENCES channel_traces(channel_trace_id),
            FOREIGN KEY(channel_id) REFERENCES channels(channel_id),
            CHECK(state IN ('PENDING','APPROVED','REJECTED','EXPIRED','LOCKED'))
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS channel_delivery_governance_policies (
            channel_id TEXT PRIMARY KEY,
            enforcement_enabled INTEGER NOT NULL,
            rate_window_seconds INTEGER NOT NULL,
            rate_max_messages INTEGER NOT NULL,
            rate_max_body_bytes INTEGER NOT NULL,
            quota_window_seconds INTEGER NOT NULL,
            quota_max_messages INTEGER NOT NULL,
            quota_max_body_bytes INTEGER NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(channel_id) REFERENCES channels(channel_id),
            CHECK(enforcement_enabled IN (0, 1)),
            CHECK(rate_window_seconds >= 0),
            CHECK(rate_max_messages >= 0),
            CHECK(rate_max_body_bytes >= 0),
            CHECK(quota_window_seconds >= 0),
            CHECK(quota_max_messages >= 0),
            CHECK(quota_max_body_bytes >= 0)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS channel_delivery_rate_windows (
            workspace_id TEXT NOT NULL,
            channel_id TEXT NOT NULL,
            window_started_at TEXT NOT NULL,
            window_ends_at TEXT NOT NULL,
            message_count INTEGER NOT NULL,
            body_bytes INTEGER NOT NULL,
            updated_at TEXT NOT NULL,
            PRIMARY KEY(workspace_id, channel_id, window_started_at),
            FOREIGN KEY(channel_id) REFERENCES channels(channel_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS channel_delivery_quota_charges (
            quota_charge_id TEXT PRIMARY KEY,
            delivery_attempt_id TEXT NOT NULL UNIQUE,
            workspace_id TEXT NOT NULL,
            channel_id TEXT NOT NULL,
            message_count INTEGER NOT NULL,
            body_bytes INTEGER NOT NULL,
            created_at TEXT NOT NULL,
            FOREIGN KEY(channel_id) REFERENCES channels(channel_id),
            FOREIGN KEY(delivery_attempt_id) REFERENCES channel_delivery_attempts(delivery_attempt_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS channel_worker_leases (
            lease_name TEXT PRIMARY KEY,
            holder_id TEXT NOT NULL,
            acquired_at TEXT NOT NULL,
            heartbeat_at TEXT NOT NULL,
            expires_at TEXT NOT NULL,
            last_tick_started_at TEXT,
            last_tick_finished_at TEXT,
            last_tick_result_summary TEXT
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS channel_task_delivery_links (
            task_delivery_link_id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            delivery_purpose TEXT NOT NULL,
            egress_event_id TEXT NOT NULL,
            delivery_attempt_id TEXT NOT NULL,
            created_at TEXT NOT NULL,
            UNIQUE(task_id, delivery_purpose)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS feishu_channel_configs (
            config_id TEXT PRIMARY KEY,
            adapter_id TEXT NOT NULL UNIQUE,
            tenant_key_summary TEXT NOT NULL DEFAULT '',
            app_id_summary TEXT NOT NULL DEFAULT '',
            app_secret_ref TEXT NOT NULL,
            verification_token_ref TEXT NOT NULL,
            encrypt_key_ref TEXT,
            encrypted_callback_enabled INTEGER NOT NULL DEFAULT 0,
            bot_user_id_summary TEXT NOT NULL DEFAULT '',
            base_url_host_summary TEXT NOT NULL,
            callback_public_url_summary TEXT NOT NULL,
            event_mode TEXT NOT NULL DEFAULT 'callback_http',
            enabled_event_types_json TEXT NOT NULL,
            allowed_chat_types_json TEXT NOT NULL,
            outbound_text_enabled INTEGER NOT NULL DEFAULT 0,
            network_egress_policy_ref TEXT,
            trust_policy_ref TEXT,
            readiness_state TEXT NOT NULL,
            reason_code TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    ensure_column(pool, "feishu_channel_configs", "app_id", "TEXT").await?;
    ensure_column(pool, "feishu_channel_configs", "tenant_key", "TEXT").await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS feishu_channel_check_evidence (
            evidence_id TEXT PRIMARY KEY,
            adapter_id TEXT NOT NULL,
            state TEXT NOT NULL,
            reason_code TEXT NOT NULL,
            transport TEXT NOT NULL DEFAULT 'http',
            endpoint_host_summary TEXT NOT NULL DEFAULT '',
            credential_ref_summary_json TEXT NOT NULL,
            trust_posture TEXT NOT NULL DEFAULT '',
            network_egress_posture TEXT NOT NULL DEFAULT '',
            redaction_marker TEXT NOT NULL,
            message TEXT,
            checked_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS feishu_callback_evidence (
            evidence_id TEXT PRIMARY KEY,
            adapter_id TEXT NOT NULL,
            state TEXT NOT NULL,
            reason_code TEXT NOT NULL,
            event_id_summary TEXT NOT NULL DEFAULT '',
            payload_hash_summary TEXT NOT NULL DEFAULT '',
            redaction_marker TEXT NOT NULL,
            message TEXT,
            observed_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS feishu_callback_receipts (
          receipt_id TEXT PRIMARY KEY,
          adapter_id TEXT NOT NULL,
          event_id_dedupe_key TEXT NOT NULL,
          message_id_dedupe_key TEXT NOT NULL,
          event_id_summary TEXT NOT NULL,
          message_id_summary TEXT NOT NULL,
          payload_hash_summary TEXT NOT NULL,
          reason_code TEXT NOT NULL,
          redaction_marker TEXT NOT NULL,
          observed_at TEXT NOT NULL,
          UNIQUE(adapter_id, event_id_dedupe_key),
          UNIQUE(adapter_id, message_id_dedupe_key)
        );
        "#,
    )
    .execute(pool)
    .await?;
    ensure_column(
        pool,
        "channel_delivery_attempts",
        "max_attempts",
        "INTEGER NOT NULL DEFAULT 3",
    )
    .await?;
    ensure_column(pool, "channel_delivery_attempts", "next_attempt_at", "TEXT").await?;
    ensure_column(pool, "channel_delivery_attempts", "last_error", "TEXT").await?;
    ensure_column(pool, "channel_delivery_attempts", "terminal_reason", "TEXT").await?;
    ensure_column(
        pool,
        "channel_delivery_attempts",
        "adapter_payload_hash",
        "TEXT",
    )
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS memories (
            memory_id TEXT PRIMARY KEY,
            workspace_id TEXT,
            scope TEXT NOT NULL,
            session_id TEXT,
            source_task_id TEXT,
            title TEXT NOT NULL,
            content TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            CHECK (scope IN ('USER', 'WORKSPACE', 'SESSION')),
            CHECK (
                (scope = 'USER' AND workspace_id IS NULL AND session_id IS NULL) OR
                (scope = 'WORKSPACE' AND workspace_id IS NOT NULL AND session_id IS NULL) OR
                (scope = 'SESSION' AND workspace_id IS NOT NULL AND session_id IS NOT NULL)
            ),
            FOREIGN KEY(session_id) REFERENCES sessions(session_id),
            FOREIGN KEY(source_task_id) REFERENCES tasks(task_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    ensure_column(
        pool,
        "memories",
        "authority_level",
        "TEXT NOT NULL DEFAULT 'advisory_preference'",
    )
    .await?;
    ensure_column(pool, "memories", "external_scope", "TEXT").await?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_memories_workspace_external_scope ON memories(workspace_id, external_scope)",
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS memory_evidence_chunks (
            chunk_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            normalized_content TEXT NOT NULL,
            content_byte_count INTEGER NOT NULL,
            chunk_index INTEGER NOT NULL,
            score INTEGER NOT NULL,
            lifecycle_state TEXT NOT NULL CHECK(lifecycle_state IN ('ADMITTED','DROPPED','BUFFERED','SEALED')),
            review_state TEXT NOT NULL CHECK(review_state IN ('ACCEPTED','PENDING_REVIEW','REJECTED')),
            source_kind TEXT NOT NULL,
            source_identity TEXT NOT NULL,
            source_session_id TEXT NULL,
            source_task_id TEXT NULL,
            source_goal_id TEXT NULL,
            source_tool_call_id TEXT NULL,
            source_channel_id TEXT NULL,
            source_runtime_event_id TEXT NULL,
            captured_at TEXT NOT NULL,
            normalization_version TEXT NOT NULL,
            drop_reason TEXT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS memory_evidence_source_links (
            chunk_id TEXT NOT NULL,
            source_kind TEXT NOT NULL,
            source_identity TEXT NOT NULL,
            source_detail_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            PRIMARY KEY (chunk_id, source_kind, source_identity),
            FOREIGN KEY(chunk_id) REFERENCES memory_evidence_chunks(chunk_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS maintenance_jobs (
            maintenance_job_id TEXT PRIMARY KEY,
            job_type TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            due_at TEXT NOT NULL,
            lifecycle_state TEXT NOT NULL,
            output_json TEXT,
            last_error TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            started_at TEXT,
            finished_at TEXT,
            claimed_by TEXT,
            lease_expires_at TEXT,
            fencing_token INTEGER NOT NULL DEFAULT 0
        );
        "#,
    )
    .execute(pool)
    .await?;

    // Each additive step is restartable after an interrupted development-baseline
    // upgrade. The store is not exposed until all fields/indexes are installed.
    ensure_column(pool, "maintenance_jobs", "claimed_by", "TEXT").await?;
    ensure_column(pool, "maintenance_jobs", "lease_expires_at", "TEXT").await?;
    ensure_column(
        pool,
        "maintenance_jobs",
        "fencing_token",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_maintenance_jobs_due ON maintenance_jobs(lifecycle_state, due_at, maintenance_job_id)").execute(pool).await?;
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_maintenance_jobs_type_state ON maintenance_jobs(job_type, lifecycle_state)").execute(pool).await?;

    super::memory_fts_v2::install(pool).await?;
    // Retire the derived index left by pre-release builds.
    sqlx::Executor::execute(
        pool,
        sqlx::raw_sql("DROP TABLE IF EXISTS memory_fts; DROP TABLE IF EXISTS memory_fts_metadata;"),
    )
    .await?;
    ensure_column(
        pool,
        "memories",
        "owner_id",
        "TEXT NOT NULL DEFAULT '00000000-0000-0000-0000-000000000000'",
    )
    .await?;
    // Owner scope index is created here, with the column it depends on: the local
    // legacy upgrade applies the team schema before this install runs.
    sqlx::query("CREATE INDEX IF NOT EXISTS memories_owner_scope ON memories(owner_id,scope,workspace_id,memory_id)").execute(pool).await?;
    super::semantic_memory_schema::install(pool).await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS memory_vector_index (
            memory_id TEXT PRIMARY KEY,
            workspace_id TEXT,
            scope TEXT NOT NULL,
            index_revision INTEGER NOT NULL,
            content_terms TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(memory_id) REFERENCES memories(memory_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS memory_deposition_candidates (
            candidate_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            scope TEXT NOT NULL,
            kind TEXT NOT NULL,
            state TEXT NOT NULL,
            source TEXT NOT NULL,
            rule_sub_key TEXT,
            duplicate_key TEXT NOT NULL UNIQUE,
            title_preview TEXT NOT NULL,
            content_preview TEXT NOT NULL,
            confidence_label TEXT NOT NULL,
            importance_signal TEXT,
            reason TEXT NOT NULL,
            source_event_ids_json TEXT NOT NULL,
            source_sequence_start INTEGER,
            source_sequence_end INTEGER,
            skip_reason TEXT,
            degraded_reason TEXT,
            accepted_memory_id TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            CHECK (scope IN ('USER', 'WORKSPACE', 'SESSION'))
        );
        "#,
    )
    .execute(pool)
    .await?;
    ensure_column(
        pool,
        "memory_deposition_candidates",
        "importance_signal",
        "TEXT",
    )
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS memory_importance_records (
            workspace_id TEXT NOT NULL,
            memory_id TEXT NOT NULL,
            tag TEXT NOT NULL,
            signal TEXT NOT NULL,
            source TEXT NOT NULL,
            review_state TEXT NOT NULL,
            operator_note TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (workspace_id, memory_id),
            FOREIGN KEY(memory_id) REFERENCES memories(memory_id),
            CHECK (tag IN ('high', 'medium', 'low')),
            CHECK (signal IN ('explicit_user_edict', 'repeated_tool_failure', 'stable_workspace_decision')),
            CHECK (source IN ('deposition_accepted', 'operator_override', 'heuristic_extract')),
            CHECK (review_state IN ('proposed', 'committed', 'rejected', 'overridden'))
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS memory_deposition_runs (
            run_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            trigger TEXT NOT NULL,
            source_sequence_start INTEGER,
            source_sequence_end INTEGER,
            proposed_count INTEGER NOT NULL,
            skipped_count INTEGER NOT NULL,
            degraded_count INTEGER NOT NULL,
            degraded_reason TEXT,
            duplicate_count INTEGER NOT NULL,
            created_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;
    ensure_column(pool, "memory_deposition_runs", "degraded_reason", "TEXT").await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS stewardship_goals (
            goal_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            title TEXT NOT NULL,
            success_criteria TEXT NOT NULL,
            stewardship_scope TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('ACTIVE','CLOSED','CANCELED')),
            close_reason TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS workspace_autonomy_levels (
            workspace_id TEXT PRIMARY KEY,
            level TEXT NOT NULL CHECK(level IN ('OBSERVE_ONLY','DRAFT_ONLY','ASK_BEFORE_ACTION','SCOPED_AUTO_ACTION')),
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS delegation_scopes (
            delegation_scope_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            goal_id TEXT NOT NULL,
            autonomy_level TEXT NOT NULL,
            allowed_actions_json TEXT NOT NULL,
            allowed_tools_json TEXT NOT NULL,
            allowed_channels_json TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('ACTIVE','REVOKED','EXPIRED')),
            starts_at TEXT NOT NULL,
            expires_at TEXT NOT NULL,
            grant_reason TEXT NOT NULL,
            revoke_reason TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS autonomy_audit_events (
            autonomy_audit_event_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            event_kind TEXT NOT NULL,
            delegation_scope_id TEXT,
            decision_kind TEXT NOT NULL,
            action_kind TEXT NOT NULL,
            reason TEXT NOT NULL,
            evidence TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS follow_up_tasks (
            follow_up_task_id TEXT PRIMARY KEY,
            goal_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            action_summary TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('PENDING','READY','RUNNING','COMPLETED','CANCELED','BLOCKED')),
            ready_reason TEXT NOT NULL DEFAULT '',
            cancel_reason TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(goal_id) REFERENCES stewardship_goals(goal_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS watch_triggers (
            watch_trigger_id TEXT PRIMARY KEY,
            goal_id TEXT NOT NULL,
            follow_up_task_id TEXT NOT NULL,
            kind TEXT NOT NULL CHECK(kind IN ('TIME','CHANNEL_MESSAGE','TASK_OUTCOME','MANUAL')),
            state TEXT NOT NULL CHECK(state IN ('ACTIVE','FIRED','CANCELED')),
            due_at TEXT,
            origin_schedule_intent_id TEXT,
            recurrence_kind TEXT,
            recurrence_hour INTEGER,
            recurrence_minute INTEGER,
            recurrence_weekday INTEGER,
            recurrence_day_of_month INTEGER,
            recurrence_cron TEXT,
            timezone TEXT NOT NULL DEFAULT '',
            next_due_at TEXT,
            last_fired_at TEXT,
            run_count INTEGER NOT NULL DEFAULT 0,
            failure_count INTEGER NOT NULL DEFAULT 0,
            scheduler_gate_policy TEXT NOT NULL DEFAULT 'NORMAL',
            scheduler_gate_reason TEXT,
            pause_reason TEXT NOT NULL DEFAULT '',
            degraded_reason TEXT NOT NULL DEFAULT '',
            channel_adapter_id TEXT NOT NULL DEFAULT '',
            external_thread_id TEXT NOT NULL DEFAULT '',
            task_id TEXT NOT NULL DEFAULT '',
            fire_reason TEXT NOT NULL DEFAULT '',
            cancel_reason TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(goal_id) REFERENCES stewardship_goals(goal_id),
            FOREIGN KEY(follow_up_task_id) REFERENCES follow_up_tasks(follow_up_task_id)
        );
        "#,
    )
    .execute(pool)
    .await?;
    ensure_column(pool, "watch_triggers", "origin_schedule_intent_id", "TEXT").await?;
    ensure_column(pool, "watch_triggers", "recurrence_kind", "TEXT").await?;
    ensure_column(pool, "watch_triggers", "recurrence_hour", "INTEGER").await?;
    ensure_column(pool, "watch_triggers", "recurrence_minute", "INTEGER").await?;
    ensure_column(pool, "watch_triggers", "recurrence_weekday", "INTEGER").await?;
    ensure_column(pool, "watch_triggers", "recurrence_day_of_month", "INTEGER").await?;
    ensure_column(pool, "watch_triggers", "recurrence_cron", "TEXT").await?;
    ensure_column(
        pool,
        "watch_triggers",
        "timezone",
        "TEXT NOT NULL DEFAULT ''",
    )
    .await?;
    ensure_column(pool, "watch_triggers", "next_due_at", "TEXT").await?;
    ensure_column(pool, "watch_triggers", "last_fired_at", "TEXT").await?;
    ensure_column(
        pool,
        "watch_triggers",
        "run_count",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(
        pool,
        "watch_triggers",
        "failure_count",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(
        pool,
        "watch_triggers",
        "scheduler_gate_policy",
        "TEXT NOT NULL DEFAULT 'NORMAL'",
    )
    .await?;
    ensure_column(pool, "watch_triggers", "scheduler_gate_reason", "TEXT").await?;
    ensure_column(
        pool,
        "watch_triggers",
        "pause_reason",
        "TEXT NOT NULL DEFAULT ''",
    )
    .await?;
    ensure_column(
        pool,
        "watch_triggers",
        "degraded_reason",
        "TEXT NOT NULL DEFAULT ''",
    )
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS goal_memory_links (
            goal_memory_link_id TEXT PRIMARY KEY,
            goal_id TEXT NOT NULL,
            kind TEXT NOT NULL CHECK(kind IN ('EXPERIENCE_RECORD','PROFILE_FACT','SKILL_VERSION','TASK','FOLLOW_UP_TASK','CHANNEL_EVIDENCE','LEARNING_INTENT','MEMORY_EVIDENCE_CHUNK','SCHEDULE_INTENT','WATCH_TRIGGER','SCHEDULED_AUTOMATION_RUN')),
            source_id TEXT NOT NULL,
            source_description TEXT NOT NULL,
            dedupe_key TEXT NOT NULL DEFAULT '',
            confidence INTEGER NOT NULL DEFAULT 100 CHECK(confidence >= 0 AND confidence <= 100),
            created_at TEXT NOT NULL,
            FOREIGN KEY(goal_id) REFERENCES stewardship_goals(goal_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS scheduled_automation_runs (
            scheduled_automation_run_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            goal_id TEXT NOT NULL,
            follow_up_task_id TEXT NOT NULL,
            watch_trigger_id TEXT NOT NULL,
            origin_schedule_intent_id TEXT,
            trigger_run_count INTEGER NOT NULL,
            kind TEXT NOT NULL,
            state TEXT NOT NULL,
            dedupe_key TEXT NOT NULL UNIQUE,
            action_summary TEXT NOT NULL,
            autonomy_level TEXT NOT NULL,
            autonomy_decision_kind TEXT NOT NULL,
            scheduler_gate_policy TEXT NOT NULL,
            scheduler_gate_reason TEXT NOT NULL,
            prompt_guard_verdict TEXT NOT NULL,
            approval_request_id TEXT,
            delivery_attempt_id TEXT,
            tool_call_id TEXT,
            draft_task_id TEXT,
            audit_event_id TEXT,
            blocked_reason TEXT NOT NULL DEFAULT '',
            degraded_reason TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(goal_id) REFERENCES stewardship_goals(goal_id),
            FOREIGN KEY(follow_up_task_id) REFERENCES follow_up_tasks(follow_up_task_id),
            FOREIGN KEY(watch_trigger_id) REFERENCES watch_triggers(watch_trigger_id)
        );
        "#,
    )
    .execute(pool)
    .await?;
    ensure_column(
        pool,
        "scheduled_automation_runs",
        "execution_state",
        "TEXT NOT NULL DEFAULT 'SUCCEEDED'",
    )
    .await?;
    ensure_column(
        pool,
        "scheduled_automation_runs",
        "action_state",
        "TEXT NOT NULL DEFAULT 'COMPLETED'",
    )
    .await?;
    ensure_column(
        pool,
        "scheduled_automation_runs",
        "action_identity",
        "TEXT NOT NULL DEFAULT ''",
    )
    .await?;
    ensure_column(
        pool,
        "scheduled_automation_runs",
        "attempt_count",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(
        pool,
        "scheduled_automation_runs",
        "max_attempts",
        "INTEGER NOT NULL DEFAULT 3",
    )
    .await?;
    ensure_column(pool, "scheduled_automation_runs", "next_attempt_at", "TEXT").await?;
    ensure_column(pool, "scheduled_automation_runs", "claimed_by", "TEXT").await?;
    ensure_column(
        pool,
        "scheduled_automation_runs",
        "lease_expires_at",
        "TEXT",
    )
    .await?;
    ensure_column(
        pool,
        "scheduled_automation_runs",
        "last_heartbeat_at",
        "TEXT",
    )
    .await?;
    ensure_column(
        pool,
        "scheduled_automation_runs",
        "fencing_token",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(
        pool,
        "scheduled_automation_runs",
        "execution_timeout_at",
        "TEXT",
    )
    .await?;
    ensure_column(pool, "scheduled_automation_runs", "last_error_code", "TEXT").await?;
    ensure_column(
        pool,
        "scheduled_automation_runs",
        "sanitized_error",
        "TEXT NOT NULL DEFAULT ''",
    )
    .await?;
    ensure_column(pool, "scheduled_automation_runs", "failure_class", "TEXT").await?;
    ensure_column(
        pool,
        "scheduled_automation_runs",
        "dead_lettered_at",
        "TEXT",
    )
    .await?;
    ensure_column(pool, "scheduled_automation_runs", "recovery_note", "TEXT").await?;

    sqlx::query(
        r#"
        UPDATE scheduled_automation_runs
        SET execution_state = 'SUCCEEDED',
            action_state = 'COMPLETED',
            action_identity = 'legacy:' || scheduled_automation_run_id,
            max_attempts = 3
        WHERE action_identity = ''
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE UNIQUE INDEX IF NOT EXISTS idx_scheduled_automation_occurrence
        ON scheduled_automation_runs(watch_trigger_id, trigger_run_count)
        "#,
    )
    .execute(pool)
    .await?;
    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_scheduled_automation_due_claim
        ON scheduled_automation_runs(workspace_id, execution_state, next_attempt_at, created_at, scheduled_automation_run_id)
        "#,
    )
    .execute(pool)
    .await?;
    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_scheduled_automation_expired_lease
        ON scheduled_automation_runs(execution_state, lease_expires_at, scheduled_automation_run_id)
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_watch_triggers_recurring_due
        ON watch_triggers(state, kind, next_due_at, watch_trigger_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_watch_triggers_schedule_intent
        ON watch_triggers(origin_schedule_intent_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_watch_triggers_gate_policy
        ON watch_triggers(scheduler_gate_policy, updated_at DESC, watch_trigger_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_scheduled_automation_runs_goal_updated
        ON scheduled_automation_runs(goal_id, updated_at DESC, scheduled_automation_run_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_scheduled_automation_runs_watch_trigger_run
        ON scheduled_automation_runs(watch_trigger_id, trigger_run_count);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_scheduled_automation_runs_state_updated
        ON scheduled_automation_runs(state, updated_at DESC, scheduled_automation_run_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS schedule_intents (
            schedule_intent_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            goal_id TEXT,
            goal_proposal TEXT NOT NULL,
            action_summary TEXT NOT NULL,
            recurrence_kind TEXT NOT NULL CHECK(recurrence_kind IN ('DAILY','WEEKLY','MONTHLY','CRON')),
            recurrence_hour INTEGER,
            recurrence_minute INTEGER,
            recurrence_weekday INTEGER,
            recurrence_day_of_month INTEGER,
            cron_expression TEXT NOT NULL,
            timezone TEXT NOT NULL,
            next_due_at TEXT NOT NULL,
            target_action TEXT NOT NULL CHECK(target_action IN ('DRAFT_REPORT','DRAFT_FOLLOW_UP','OBSERVE_ONLY','TOOL_AUDIT')),
            target_channel_id TEXT NOT NULL DEFAULT '',
            allowed_tools_json TEXT NOT NULL,
            required_autonomy_level TEXT NOT NULL,
            source_text TEXT NOT NULL,
            prompt_guard_verdict TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('PENDING_REVIEW','REVIEW_NEEDED','CLARIFICATION_NEEDED','APPROVED','CANCELED','BLOCKED')),
            review_state TEXT NOT NULL CHECK(review_state IN ('PENDING_REVIEW','APPROVED','REJECTED')),
            review_note TEXT NOT NULL DEFAULT '',
            blocked_reason TEXT NOT NULL DEFAULT '',
            cancel_reason TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(goal_id) REFERENCES stewardship_goals(goal_id)
        );
        "#,
    )
    .execute(pool)
    .await?;
    ensure_column(
        pool,
        "schedule_intents",
        "missed_run_policy",
        "TEXT NOT NULL DEFAULT 'RUN_LATEST_ONLY'",
    )
    .await?;
    ensure_column(
        pool,
        "schedule_intents",
        "retry_policy",
        "TEXT NOT NULL DEFAULT 'DEGRADE_AFTER_LIMIT'",
    )
    .await?;
    ensure_column(
        pool,
        "goal_memory_links",
        "dedupe_key",
        "TEXT NOT NULL DEFAULT ''",
    )
    .await?;
    ensure_column(
        pool,
        "goal_memory_links",
        "confidence",
        "INTEGER NOT NULL DEFAULT 100 CHECK(confidence >= 0 AND confidence <= 100)",
    )
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS session_context_projections (
            projection_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL UNIQUE,
            workspace_id TEXT NOT NULL,
            through_sequence_no INTEGER NOT NULL,
            compressed_transcript TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id),
            CHECK (through_sequence_no >= 1)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS tool_output_context_projections (
            projection_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            task_id TEXT NOT NULL,
            tool_call_id TEXT NOT NULL UNIQUE,
            tool_name TEXT NOT NULL,
            original_output_json TEXT NOT NULL,
            compacted_output_json TEXT NOT NULL,
            evidence_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS compaction_checkpoints (
            checkpoint_id TEXT PRIMARY KEY NOT NULL,
            session_id TEXT NOT NULL,
            layer TEXT NOT NULL,
            trigger_reason TEXT NOT NULL,
            source_sequence_start INTEGER NOT NULL,
            source_sequence_end INTEGER NOT NULL,
            input_bytes INTEGER NOT NULL,
            output_bytes INTEGER NOT NULL,
            input_units INTEGER NOT NULL,
            output_units INTEGER NOT NULL,
            retention_policy TEXT NOT NULL,
            dropped_policy TEXT NOT NULL,
            source_projection_id TEXT,
            retry_attempt_id TEXT,
            created_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS llm_compaction_breakers (
            session_id TEXT PRIMARY KEY NOT NULL,
            state TEXT NOT NULL,
            reason TEXT,
            consecutive_failures INTEGER NOT NULL DEFAULT 0,
            opened_at TEXT,
            half_open_probe_started_at TEXT,
            latest_attempt_id TEXT,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS workspace_reduction_policy_overrides (
            workspace_id TEXT PRIMARY KEY NOT NULL,
            override_json TEXT NOT NULL,
            policy_digest TEXT NOT NULL,
            rollback_owner_note TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS workspace_frontier_runtime_policy_overrides (
            workspace_id TEXT PRIMARY KEY NOT NULL,
            override_json TEXT NOT NULL,
            policy_digest TEXT NOT NULL,
            rollback_owner_note TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_workspace_frontier_runtime_policy_overrides_updated
        ON workspace_frontier_runtime_policy_overrides(updated_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_workspace_reduction_policy_overrides_updated
        ON workspace_reduction_policy_overrides(updated_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS reduction_invocation_metric_samples (
            sample_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            task_id TEXT NULL,
            policy_digest TEXT NOT NULL,
            policy_source TEXT NOT NULL,
            provider TEXT NOT NULL,
            model TEXT NOT NULL,
            effective_max_context_units INTEGER NOT NULL,
            invocation_kind TEXT NOT NULL,
            sample_schema_revision INTEGER NOT NULL,
            effective_units_before INTEGER NOT NULL,
            effective_units_after INTEGER NOT NULL,
            reduction_apply_mode TEXT NOT NULL,
            reduction_outcome TEXT NOT NULL,
            reduction_stage TEXT NOT NULL,
            context_exhausted INTEGER NOT NULL,
            compaction_disabled INTEGER NOT NULL,
            replay_baseline_skipped INTEGER NOT NULL,
            degraded_reason TEXT NULL,
            recorded_at_unix_secs INTEGER NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_reduction_invocation_metric_samples_rollup
        ON reduction_invocation_metric_samples(
            workspace_id,
            policy_digest,
            policy_source,
            provider,
            model,
            effective_max_context_units,
            invocation_kind,
            sample_schema_revision,
            recorded_at_unix_secs
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS canary_promotion_records (
          record_id TEXT PRIMARY KEY,
          workspace_id TEXT NOT NULL,
          baseline_policy_digest TEXT NOT NULL,
          canary_policy_digest TEXT NOT NULL,
          baseline_policy_source TEXT NOT NULL,
          canary_policy_source TEXT NOT NULL,
          provider TEXT NOT NULL,
          model TEXT NOT NULL,
          effective_max_context_units INTEGER NOT NULL,
          invocation_kind TEXT NOT NULL,
          sample_schema_revision INTEGER NOT NULL,
          baseline_window_start_unix_secs INTEGER NOT NULL,
          baseline_window_end_unix_secs INTEGER NOT NULL,
          canary_window_start_unix_secs INTEGER NOT NULL,
          canary_window_end_unix_secs INTEGER NOT NULL,
          baseline_eligible_invocation_count INTEGER NOT NULL,
          canary_eligible_invocation_count INTEGER NOT NULL,
          baseline_context_exhausted_rate_bps INTEGER NOT NULL,
          canary_context_exhausted_rate_bps INTEGER NOT NULL,
          baseline_compaction_disabled_rate_bps INTEGER NOT NULL,
          canary_compaction_disabled_rate_bps INTEGER NOT NULL,
          baseline_replay_baseline_skip_rate_bps INTEGER NOT NULL,
          canary_replay_baseline_skip_rate_bps INTEGER NOT NULL,
          baseline_llm_attempt_count INTEGER NOT NULL DEFAULT 0,
          canary_llm_attempt_count INTEGER NOT NULL DEFAULT 0,
          baseline_llm_breaker_open_count INTEGER NOT NULL DEFAULT 0,
          canary_llm_breaker_open_count INTEGER NOT NULL DEFAULT 0,
          baseline_llm_validation_failure_count INTEGER NOT NULL DEFAULT 0,
          canary_llm_validation_failure_count INTEGER NOT NULL DEFAULT 0,
          baseline_llm_provider_timeout_count INTEGER NOT NULL DEFAULT 0,
          canary_llm_provider_timeout_count INTEGER NOT NULL DEFAULT 0,
          baseline_pressure_p95_x100 INTEGER,
          canary_pressure_p95_x100 INTEGER,
          pressure_improvement_x100 INTEGER,
          degraded_reason_nonzero INTEGER NOT NULL,
          slo_verdict TEXT NOT NULL,
          insufficient_data_reason TEXT,
          rollback_owner TEXT NOT NULL,
          operator_note TEXT,
          recorded_at_unix_secs INTEGER NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    ensure_column(
        pool,
        "canary_promotion_records",
        "baseline_llm_attempt_count",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(
        pool,
        "canary_promotion_records",
        "canary_llm_attempt_count",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(
        pool,
        "canary_promotion_records",
        "baseline_llm_breaker_open_count",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(
        pool,
        "canary_promotion_records",
        "canary_llm_breaker_open_count",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(
        pool,
        "canary_promotion_records",
        "baseline_llm_validation_failure_count",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(
        pool,
        "canary_promotion_records",
        "canary_llm_validation_failure_count",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(
        pool,
        "canary_promotion_records",
        "baseline_llm_provider_timeout_count",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(
        pool,
        "canary_promotion_records",
        "canary_llm_provider_timeout_count",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_canary_promotion_records_workspace_time
        ON canary_promotion_records(workspace_id, recorded_at_unix_secs DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS context_guard_states (
            session_id TEXT PRIMARY KEY NOT NULL,
            compaction_disabled INTEGER NOT NULL,
            consecutive_compaction_failures INTEGER NOT NULL,
            last_utilization_pct INTEGER,
            last_failure_reason TEXT,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS llm_compaction_attempts (
            attempt_id TEXT PRIMARY KEY NOT NULL,
            session_id TEXT NOT NULL,
            checkpoint_id TEXT,
            layer TEXT NOT NULL,
            mode TEXT NOT NULL,
            provider_label TEXT,
            model_label TEXT,
            input_units INTEGER NOT NULL,
            output_units INTEGER NOT NULL,
            result_state TEXT NOT NULL,
            fallback_reason TEXT,
            validation_failure TEXT,
            breaker_reason TEXT,
            cost_micros INTEGER,
            created_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    ensure_column(
        pool,
        "session_context_projections",
        "source_first_sequence_no",
        "INTEGER NOT NULL DEFAULT 1",
    )
    .await?;
    ensure_column(
        pool,
        "session_context_projections",
        "source_last_sequence_no",
        "INTEGER NOT NULL DEFAULT 1",
    )
    .await?;
    ensure_column(
        pool,
        "session_context_projections",
        "source_event_count",
        "INTEGER NOT NULL DEFAULT 1",
    )
    .await?;
    ensure_column(
        pool,
        "session_context_projections",
        "compression_reason",
        "TEXT NOT NULL DEFAULT 'legacy_projection'",
    )
    .await?;
    ensure_column(
        pool,
        "session_context_projections",
        "payload_encoding",
        "TEXT NOT NULL DEFAULT 'legacy_transcript_v0190'",
    )
    .await?;
    sqlx::query(
        "UPDATE session_context_projections
         SET payload_encoding = 'deterministic_frontier_json_v1'
         WHERE compression_reason = 'deterministic_frontier_v1'",
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE UNIQUE INDEX IF NOT EXISTS idx_frontier_checkpoint_projection
        ON compaction_checkpoints(source_projection_id)
        WHERE layer = 'prompt_replay'
          AND trigger_reason = 'deterministic_frontier_v1';
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS session_projection_repairs (
            repair_id TEXT PRIMARY KEY NOT NULL,
            session_id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            projection_id TEXT NOT NULL,
            through_sequence_no INTEGER NOT NULL,
            source_first_sequence_no INTEGER NOT NULL,
            source_last_sequence_no INTEGER NOT NULL,
            source_event_count INTEGER NOT NULL,
            reason TEXT NOT NULL,
            created_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id)
        );
        CREATE INDEX IF NOT EXISTS idx_session_projection_repairs_projection_time
        ON session_projection_repairs(projection_id, created_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS semantic_fold_breakers (
            workspace_id TEXT NOT NULL,
            route_id TEXT NOT NULL,
            provider_id TEXT NOT NULL,
            model_id TEXT NOT NULL,
            data_processing_policy_id TEXT NOT NULL,
            data_processing_policy_revision INTEGER NOT NULL,
            state TEXT NOT NULL,
            reason TEXT,
            consecutive_failures INTEGER NOT NULL,
            opened_at TEXT,
            half_open_probe_started_at TEXT,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (
                workspace_id,
                route_id,
                provider_id,
                model_id,
                data_processing_policy_id,
                data_processing_policy_revision
            )
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS frontier_store_breakers (
            session_id TEXT PRIMARY KEY NOT NULL,
            state TEXT NOT NULL,
            reason TEXT,
            consecutive_failures INTEGER NOT NULL,
            opened_at TEXT,
            half_open_probe_started_at TEXT,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS frontier_store_failures (
            attempt_id TEXT PRIMARY KEY NOT NULL,
            session_id TEXT NOT NULL,
            projection_id TEXT,
            operation TEXT NOT NULL,
            failure_kind TEXT NOT NULL,
            expected_frontier INTEGER,
            candidate_frontier INTEGER,
            created_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id)
        );
        CREATE INDEX IF NOT EXISTS idx_frontier_store_failures_session_time
        ON frontier_store_failures(session_id, created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_frontier_store_failures_projection_time
        ON frontier_store_failures(projection_id, created_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_stewardship_goals_state_updated
        ON stewardship_goals(state, updated_at DESC, goal_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_workspace_autonomy_levels_updated
        ON workspace_autonomy_levels(updated_at DESC, workspace_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_delegation_scopes_workspace_state
        ON delegation_scopes(workspace_id, state, updated_at DESC, delegation_scope_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_delegation_scopes_goal_state
        ON delegation_scopes(goal_id, state, expires_at, delegation_scope_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_autonomy_audit_events_workspace_created
        ON autonomy_audit_events(workspace_id, created_at DESC, autonomy_audit_event_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_autonomy_audit_events_scope_created
        ON autonomy_audit_events(delegation_scope_id, created_at DESC, autonomy_audit_event_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_follow_up_tasks_goal_updated
        ON follow_up_tasks(goal_id, updated_at DESC, follow_up_task_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_follow_up_tasks_state_updated
        ON follow_up_tasks(state, updated_at DESC, follow_up_task_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_watch_triggers_due_state
        ON watch_triggers(state, due_at, watch_trigger_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_watch_triggers_channel_signal
        ON watch_triggers(state, kind, channel_adapter_id, external_thread_id, updated_at, watch_trigger_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_watch_triggers_task_signal
        ON watch_triggers(state, kind, task_id, updated_at, watch_trigger_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_watch_triggers_goal_updated
        ON watch_triggers(goal_id, updated_at DESC, watch_trigger_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_goal_memory_links_goal_created
        ON goal_memory_links(goal_id, created_at DESC, goal_memory_link_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_schedule_intents_workspace_state_updated
        ON schedule_intents(workspace_id, state, updated_at DESC, schedule_intent_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_schedule_intents_goal_updated
        ON schedule_intents(goal_id, updated_at DESC, schedule_intent_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_schedule_intents_next_due
        ON schedule_intents(next_due_at, state, schedule_intent_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE UNIQUE INDEX IF NOT EXISTS idx_goal_memory_links_goal_dedupe
        ON goal_memory_links(goal_id, dedupe_key);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channels_adapter_id
        ON channels(adapter_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_identity_lookup
        ON channel_identity_bindings(channel_id, external_user_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_thread_lookup
        ON channel_thread_bindings(channel_id, external_thread_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_ingress_idempotency
        ON channel_ingress_events(channel_id, external_message_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_delivery_state
        ON channel_delivery_attempts(state, created_at DESC, delivery_attempt_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_traces_channel_created
        ON channel_traces(channel_id, created_at DESC, channel_trace_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_ingress_diagnostics_trace
        ON channel_ingress_diagnostics(channel_trace_id, normalized_at, ingress_diagnostic_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE UNIQUE INDEX IF NOT EXISTS idx_channel_egress_delivery_reference_unique
        ON channel_egress_events(delivery_purpose, delivery_reference_id)
        WHERE delivery_reference_id IS NOT NULL;
        "#,
    )
    .execute(pool)
    .await?;
    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_binding_decisions_trace
        ON channel_binding_decisions(channel_trace_id, created_at, binding_decision_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_egress_events_trace
        ON channel_egress_events(channel_trace_id, created_at, egress_event_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_delivery_attempts_trace
        ON channel_delivery_attempts(channel_trace_id, created_at, delivery_attempt_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_pairing_active
        ON channel_pairing_challenges(
            channel_id, external_user_id, external_thread_id, state, expires_at
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_pairing_trace_created
        ON channel_pairing_challenges(channel_trace_id, created_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_delivery_rate_window_expiry
        ON channel_delivery_rate_windows(window_ends_at);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_delivery_quota_usage
        ON channel_delivery_quota_charges(workspace_id, channel_id, created_at);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_worker_leases_expires
        ON channel_worker_leases(expires_at);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_task_delivery_links_task
        ON channel_task_delivery_links(task_id, delivery_purpose);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_binding_decisions_channel_created
        ON channel_binding_decisions(channel_id, created_at DESC, binding_decision_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_binding_decisions_identity_thread
        ON channel_binding_decisions(channel_id, external_user_id, external_thread_id, created_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_ingress_diagnostics_channel_message
        ON channel_ingress_diagnostics(channel_id, external_message_id, created_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_channel_ingress_diagnostics_channel_created
        ON channel_ingress_diagnostics(channel_id, created_at DESC, ingress_diagnostic_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_feishu_channel_check_evidence_adapter_checked_at
        ON feishu_channel_check_evidence(adapter_id, checked_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_feishu_callback_evidence_adapter_observed_at
        ON feishu_callback_evidence(adapter_id, observed_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_feishu_callback_receipts_adapter_observed_at
        ON feishu_callback_receipts(adapter_id, observed_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_tasks_session_created
        ON tasks(session_id, created_at DESC, task_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_tasks_created
        ON tasks(created_at DESC, task_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_session_context_projections_session_updated
        ON session_context_projections(session_id, updated_at DESC, projection_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_tool_output_context_projections_session_created
        ON tool_output_context_projections(session_id, created_at DESC, projection_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_compaction_checkpoints_session_created
        ON compaction_checkpoints(session_id, created_at DESC, checkpoint_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_llm_compaction_attempts_session_created
        ON llm_compaction_attempts(session_id, created_at DESC, attempt_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_memories_workspace_scope_updated
        ON memories(workspace_id, scope, updated_at DESC, memory_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_memories_session_updated
        ON memories(session_id, updated_at DESC, memory_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_memories_scope_updated
        ON memories(scope, updated_at DESC, memory_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_memories_source_task
        ON memories(source_task_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_memory_evidence_goal_view
        ON memory_evidence_chunks(workspace_id, source_goal_id, lifecycle_state, review_state, score DESC, updated_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_memory_evidence_session_view
        ON memory_evidence_chunks(workspace_id, source_session_id, lifecycle_state, review_state, score DESC, updated_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_memory_evidence_workspace_view
        ON memory_evidence_chunks(workspace_id, lifecycle_state, review_state, score DESC, updated_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_memory_evidence_source_identity
        ON memory_evidence_chunks(source_kind, source_identity);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_memory_deposition_candidates_workspace_created
        ON memory_deposition_candidates(workspace_id, created_at DESC, candidate_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_memory_importance_records_workspace_state_updated
        ON memory_importance_records(workspace_id, review_state, updated_at DESC, memory_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_memory_deposition_runs_workspace_created
        ON memory_deposition_runs(workspace_id, created_at DESC, run_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_tool_calls_task_created
        ON tool_calls(task_id, created_at DESC, tool_call_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_background_jobs_due_state
        ON background_jobs(lifecycle_state, due_at, background_job_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_background_jobs_scheduler_due
        ON background_jobs(execution_state, next_attempt_at, due_at, background_job_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_background_jobs_scheduler_lease
        ON background_jobs(execution_state, lease_expires_at, background_job_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_background_jobs_session_created
        ON background_jobs(session_id, created_at DESC, background_job_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_approval_requests_expiry
        ON approval_requests(approval_state, approval_source, expires_at, approval_request_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_approval_requests_session_created
        ON approval_requests(session_id, created_at DESC, approval_request_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_approval_requests_task_created
        ON approval_requests(task_id, created_at DESC, approval_request_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_remembered_approval_profile_pattern
        ON remembered_approval_decisions(profile_id, pattern_key, remembered_approval_id);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_remembered_approval_profile_created
        ON remembered_approval_decisions(profile_id, created_at DESC, remembered_approval_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_budget_charges_session_created
        ON budget_charges(session_id, created_at DESC, budget_charge_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_gateway_session_bindings_session_updated
        ON gateway_session_bindings(session_id, updated_at DESC, binding_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_task_events_task_sequence
        ON task_events(task_id, sequence_no);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_experience_records_session_updated
        ON experience_records(session_id, updated_at DESC, experience_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_experience_records_source_range
        ON experience_records(session_id, source_first_sequence_no, source_last_sequence_no);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE UNIQUE INDEX IF NOT EXISTS idx_learning_intents_workspace_dedupe
        ON learning_intents(workspace_id, dedupe_key);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_learning_intents_workspace_state_updated
        ON learning_intents(workspace_id, review_state, updated_at DESC, learning_intent_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_learning_intents_source_session_updated
        ON learning_intents(source_session_id, updated_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_learning_intents_source_goal_updated
        ON learning_intents(source_goal_id, updated_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_profile_facts_state_updated
        ON profile_facts(state, updated_at DESC, profile_fact_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_profile_facts_workspace_state_updated
        ON profile_facts(workspace_id, state, updated_at DESC, profile_fact_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_profile_facts_owner_state_scope_updated
        ON profile_facts(owner_id, state, scope, updated_at DESC, profile_fact_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_skill_candidates_state_updated
        ON skill_candidates(state, updated_at DESC, skill_candidate_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_skill_candidates_risk_state_updated
        ON skill_candidates(risk_label, state, updated_at DESC, skill_candidate_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_skill_registry_entries_state_updated
        ON skill_registry_entries(state, updated_at DESC, skill_registry_entry_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_skill_versions_entry_version
        ON skill_versions(skill_registry_entry_id, version DESC, skill_version_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_skill_versions_rollout_updated
        ON skill_versions(rollout_state, updated_at DESC, skill_version_id DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS scheduler_recovery_previews (
            token_digest TEXT PRIMARY KEY,
            work_kind TEXT NOT NULL,
            work_id TEXT NOT NULL,
            expected_state TEXT NOT NULL,
            expected_updated_at TEXT NOT NULL,
            recovery_reason_code TEXT NOT NULL,
            proposed_disposition TEXT NOT NULL,
            created_at TEXT NOT NULL,
            expires_at TEXT NOT NULL,
            consumed_at TEXT
        );

        CREATE INDEX IF NOT EXISTS idx_scheduler_recovery_previews_expiry
        ON scheduler_recovery_previews(consumed_at, expires_at);

        CREATE TABLE IF NOT EXISTS scheduler_operator_audit_events (
            audit_event_id TEXT PRIMARY KEY,
            action TEXT NOT NULL,
            work_kind TEXT NOT NULL,
            work_id TEXT NOT NULL,
            expected_state TEXT,
            expected_updated_at TEXT,
            observed_state TEXT,
            observed_updated_at TEXT,
            result_code TEXT NOT NULL,
            resulting_state TEXT,
            reason_code TEXT,
            operator_reason TEXT,
            preview_token_digest TEXT,
            preview_expires_at TEXT,
            created_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_scheduler_operator_audit_work_created
        ON scheduler_operator_audit_events(work_kind, work_id, created_at DESC);
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS calibration_states (
            provider_id TEXT NOT NULL,
            model_id TEXT NOT NULL,
            estimator_revision INTEGER NOT NULL,
            policy_revision INTEGER NOT NULL,
            sample_count INTEGER NOT NULL,
            ewma_ratio_millis INTEGER NOT NULL,
            last_observed_ratio_millis INTEGER NOT NULL,
            updated_at TEXT NOT NULL,
            PRIMARY KEY(provider_id, model_id, estimator_revision, policy_revision)
        );

        CREATE TABLE IF NOT EXISTS calibration_observations (
            observation_id TEXT PRIMARY KEY,
            observation_digest TEXT NOT NULL,
            provider_id TEXT NOT NULL,
            model_id TEXT NOT NULL,
            estimator_revision INTEGER NOT NULL,
            policy_revision INTEGER NOT NULL,
            observed_ratio_millis INTEGER NOT NULL,
            observed_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_calibration_observations_key_time
        ON calibration_observations(
            provider_id, model_id, estimator_revision, policy_revision, observed_at
        );
        "#,
    )
    .execute(pool)
    .await?;

    super::team_schema::apply_team_schema(pool).await?;
    super::subagent_schema::apply(pool).await?;
    super::workspace_files::install(pool).await?;
    super::session_workspace::install(pool).await?;
    super::repository::install(pool).await?;
    super::team_execution::install(pool).await?;
    super::team_audit::install(pool).await?;
    super::team_governance::install(pool).await?;

    // Additive managed fixed-program run ledger; no existing table is altered.
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS program_runs_v1 (
            run_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            task_id TEXT NOT NULL,
            program_id TEXT NOT NULL,
            registry_digest TEXT NOT NULL,
            subcommand TEXT NOT NULL,
            classification TEXT NOT NULL,
            argv_json TEXT NOT NULL,
            argv_digest TEXT NOT NULL,
            intent_id TEXT NOT NULL,
            recovery_of TEXT,
            state TEXT NOT NULL,
            outcome TEXT,
            exit_code INTEGER,
            elapsed_ms INTEGER,
            link_json TEXT,
            handle_id TEXT,
            artifact_refs_json TEXT,
            started_at TEXT NOT NULL,
            finished_at TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_program_runs_scope_state
            ON program_runs_v1(workspace_id, session_id, program_id, state, started_at DESC);
        CREATE INDEX IF NOT EXISTS idx_program_runs_intent
            ON program_runs_v1(workspace_id, intent_id, started_at DESC);
        CREATE INDEX IF NOT EXISTS idx_program_runs_state
            ON program_runs_v1(state);
        "#,
    )
    .execute(pool)
    .await?;

    // v0.30.2 additive columns: `RUNNING` handle ownership and redacted output
    // artifact references. Both are nullable, so existing v0.30.1 ledgers keep
    // loading unchanged.
    ensure_column(pool, "program_runs_v1", "handle_id", "TEXT").await?;
    ensure_column(pool, "program_runs_v1", "artifact_refs_json", "TEXT").await?;

    normalize_scheduler_lease_timestamps(pool).await?;
    Ok(())
}

pub(crate) async fn apply_v0200_authority_schema(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS approval_authority_metadata_v1 (
            singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
            schema_revision INTEGER NOT NULL CHECK(schema_revision = 1),
            runtime_epoch TEXT NOT NULL CHECK(runtime_epoch = 'v0.20.0-m6'),
            migration_state TEXT NOT NULL CHECK(migration_state IN ('STAGED','ACTIVE','COMPLETE')),
            upgraded_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS scoped_approval_requests_v1 (
            request_id TEXT PRIMARY KEY,
            requested_execution_id TEXT NOT NULL,
            task_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            turn_id TEXT NOT NULL,
            tool_call_id TEXT NOT NULL,
            origin TEXT NOT NULL CHECK(origin IN ('LOCAL_INTERACTIVE','ACP','CHANNEL','SCHEDULER','LOCAL_EXECUTABLE','MCP_STDIO','REMOTE_HTTP','REMOTE_SSE')),
            operator_routing_identity TEXT NOT NULL,
            tool_name TEXT NOT NULL,
            tool_descriptor_digest TEXT NOT NULL CHECK(length(tool_descriptor_digest) = 71 AND substr(tool_descriptor_digest, 1, 7) = 'sha256:' AND substr(tool_descriptor_digest, 8) NOT GLOB '*[^0-9a-f]*'),
            risk_classes_json TEXT NOT NULL,
            reason_codes_json TEXT NOT NULL,
            redacted_summary_json TEXT NOT NULL,
            backend_kind TEXT NOT NULL CHECK(backend_kind IN ('BROKERED_IN_PROCESS','REMOTE_EGRESS','DOCKER','WINDOWS_NATIVE','LINUX_NATIVE','HOST_ELEVATED')),
            execution_plan_digest TEXT NOT NULL CHECK(length(execution_plan_digest) = 71 AND substr(execution_plan_digest, 1, 7) = 'sha256:' AND substr(execution_plan_digest, 8) NOT GLOB '*[^0-9a-f]*'),
            candidate_grant_scope_digest TEXT CHECK(candidate_grant_scope_digest IS NULL OR (length(candidate_grant_scope_digest) = 71 AND substr(candidate_grant_scope_digest, 1, 7) = 'sha256:' AND substr(candidate_grant_scope_digest, 8) NOT GLOB '*[^0-9a-f]*')),
            candidate_grant_scope_json TEXT,
            requested_scope TEXT NOT NULL CHECK(requested_scope IN ('ONCE','SESSION','EXACT_RULE')),
            legal_scopes_json TEXT NOT NULL,
            effective_scope TEXT CHECK(effective_scope IS NULL OR effective_scope IN ('ONCE','SESSION','EXACT_RULE')),
            policy_revision TEXT NOT NULL,
            lifecycle_state TEXT NOT NULL CHECK(lifecycle_state IN ('PENDING','APPROVED','DENIED','EXPIRED','STALE','ORPHANED','CONSUMED')),
            expires_at TEXT NOT NULL,
            decision_actor TEXT,
            decision_note TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            CHECK((candidate_grant_scope_digest IS NULL) = (candidate_grant_scope_json IS NULL))
        );

        CREATE TABLE IF NOT EXISTS pending_output_bindings_v1 (
            request_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            workspace_root TEXT NOT NULL,
            session_id TEXT NOT NULL,
            task_id TEXT NOT NULL,
            process_tool_call_id TEXT NOT NULL,
            provider_tool_call_id TEXT,
            completion_mode TEXT NOT NULL CHECK(completion_mode IN ('tool_prompt','model_turn_loop')),
            source_execution_id TEXT NOT NULL UNIQUE,
            candidate_digest TEXT NOT NULL,
            opaque_locator TEXT NOT NULL,
            service_root_authority_digest TEXT NOT NULL,
            backend_generation INTEGER NOT NULL CHECK(backend_generation > 0),
            max_entries INTEGER NOT NULL CHECK(max_entries BETWEEN 1 AND 4096),
            max_total_bytes INTEGER NOT NULL CHECK(max_total_bytes > 0),
            evidence_digest TEXT NOT NULL,
            expires_at TEXT NOT NULL,
            FOREIGN KEY(request_id) REFERENCES scoped_approval_requests_v1(request_id)
        );

        CREATE TABLE IF NOT EXISTS policy_tool_bindings (
            request_id TEXT PRIMARY KEY REFERENCES scoped_approval_requests_v1(request_id),
            binding_json TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS scoped_process_continuations_v1 (
            request_id TEXT PRIMARY KEY REFERENCES scoped_approval_requests_v1(request_id),
            session_id TEXT NOT NULL,
            turn_id TEXT NOT NULL,
            continuation_json TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS approval_grants_v1 (
            grant_id TEXT PRIMARY KEY,
            source_request_id TEXT NOT NULL UNIQUE,
            grant_scope_digest TEXT NOT NULL CHECK(length(grant_scope_digest) = 71 AND substr(grant_scope_digest, 1, 7) = 'sha256:' AND substr(grant_scope_digest, 8) NOT GLOB '*[^0-9a-f]*'),
            canonical_scope_json TEXT NOT NULL,
            grant_state TEXT NOT NULL CHECK(grant_state IN ('ACTIVE','REVOKED','EXPIRED')),
            use_count INTEGER NOT NULL CHECK(use_count >= 0),
            expires_at TEXT NOT NULL,
            revoked_at TEXT,
            revocation_actor TEXT,
            revocation_note TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY(source_request_id) REFERENCES scoped_approval_requests_v1(request_id)
        );

        CREATE TABLE IF NOT EXISTS approval_audit_events_v1 (
            audit_event_id TEXT PRIMARY KEY,
            request_id TEXT NOT NULL,
            sequence_no INTEGER NOT NULL CHECK(sequence_no >= 0),
            event_kind TEXT NOT NULL CHECK(event_kind IN ('REQUESTED','APPROVED','DENIED','EXPIRED','STALE','ORPHANED','CONSUMED','GRANT_REVOKED')),
            redacted_payload_json TEXT NOT NULL,
            recorded_at TEXT NOT NULL,
            FOREIGN KEY(request_id) REFERENCES scoped_approval_requests_v1(request_id),
            UNIQUE(request_id, sequence_no)
        );

        CREATE TABLE IF NOT EXISTS execution_intents_v1 (
            execution_id TEXT PRIMARY KEY,
            effect_kind TEXT NOT NULL DEFAULT 'SANDBOX_PROCESS' CHECK(effect_kind IN ('SANDBOX_PROCESS','BROKERED_OUTPUT_APPLY')),
            request_id TEXT NOT NULL,
            grant_id TEXT,
            execution_plan_digest TEXT NOT NULL CHECK(length(execution_plan_digest) = 71 AND substr(execution_plan_digest, 1, 7) = 'sha256:' AND substr(execution_plan_digest, 8) NOT GLOB '*[^0-9a-f]*'),
            grant_scope_digest TEXT CHECK(grant_scope_digest IS NULL OR (length(grant_scope_digest) = 71 AND substr(grant_scope_digest, 1, 7) = 'sha256:' AND substr(grant_scope_digest, 8) NOT GLOB '*[^0-9a-f]*')),
            lifecycle_state TEXT NOT NULL CHECK(lifecycle_state IN ('INTENT','PREPARED','STARTING','RUNNING','SUCCEEDED','FAILED','ABORTED','START_AMBIGUOUS')),
            state_revision INTEGER NOT NULL CHECK(state_revision >= 0),
            lease_nonce TEXT NOT NULL,
            owner_token_secret TEXT NOT NULL,
            prepared_evidence_bytes BLOB,
            prepared_evidence_digest TEXT CHECK(prepared_evidence_digest IS NULL OR (length(prepared_evidence_digest) = 71 AND substr(prepared_evidence_digest, 1, 7) = 'sha256:' AND substr(prepared_evidence_digest, 8) NOT GLOB '*[^0-9a-f]*')),
            activation_attempted_at TEXT,
            final_reason_code TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            CHECK((grant_id IS NULL) = (grant_scope_digest IS NULL)),
            CHECK((prepared_evidence_bytes IS NULL) = (prepared_evidence_digest IS NULL)),
            FOREIGN KEY(request_id) REFERENCES scoped_approval_requests_v1(request_id),
            FOREIGN KEY(grant_id) REFERENCES approval_grants_v1(grant_id)
        );

        CREATE TABLE IF NOT EXISTS execution_audit_events_v1 (
            audit_event_id TEXT PRIMARY KEY,
            execution_id TEXT NOT NULL,
            sequence_no INTEGER NOT NULL CHECK(sequence_no >= 0),
            event_kind TEXT NOT NULL CHECK(event_kind IN ('INTENT_RECORDED','PREPARED_RECORDED','STARTING_RECORDED','RUNNING_RECORDED','SUCCEEDED','FAILED','ABORTED','START_AMBIGUOUS')),
            redacted_payload_json TEXT NOT NULL,
            recorded_at TEXT NOT NULL,
            FOREIGN KEY(execution_id) REFERENCES execution_intents_v1(execution_id),
            UNIQUE(execution_id, sequence_no)
        );

        CREATE TABLE IF NOT EXISTS effect_audit_breaker_v1 (
            singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
            breaker_state TEXT NOT NULL CHECK(breaker_state IN ('UNKNOWN','OPEN','CLOSED')),
            epoch INTEGER NOT NULL CHECK(epoch >= 0),
            reason_code TEXT,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS audit_breaker_incidents_v1 (
            incident_id TEXT PRIMARY KEY,
            execution_id TEXT NOT NULL UNIQUE,
            attempted_terminal_state TEXT NOT NULL CHECK(attempted_terminal_state IN ('SUCCEEDED','FAILED','ABORTED','START_AMBIGUOUS')),
            reason_code TEXT NOT NULL,
            incident_state TEXT NOT NULL CHECK(incident_state IN ('UNRESOLVED','RESOLVED')),
            created_at TEXT NOT NULL,
            resolved_at TEXT,
            resolution_actor TEXT,
            resolution_note TEXT,
            FOREIGN KEY(execution_id) REFERENCES execution_intents_v1(execution_id)
        );

        CREATE TABLE IF NOT EXISTS legacy_remembered_approval_audit_v1 (
            legacy_record_id TEXT PRIMARY KEY,
            profile_id TEXT,
            source_identity_digest TEXT NOT NULL CHECK(length(source_identity_digest) = 71 AND substr(source_identity_digest, 1, 7) = 'sha256:' AND substr(source_identity_digest, 8) NOT GLOB '*[^0-9a-f]*'),
            source_decision TEXT NOT NULL,
            migration_state TEXT NOT NULL CHECK(migration_state = 'LEGACY_INACTIVE'),
            source_created_at TEXT NOT NULL,
            migrated_at TEXT NOT NULL
        );

        CREATE UNIQUE INDEX IF NOT EXISTS ux_scoped_approval_requests_v1_call
          ON scoped_approval_requests_v1(task_id, session_id, turn_id, tool_call_id);
        CREATE INDEX IF NOT EXISTS ix_scoped_approval_requests_v1_state_expiry
          ON scoped_approval_requests_v1(lifecycle_state, expires_at);
        CREATE INDEX IF NOT EXISTS ix_approval_grants_v1_active_digest_expiry
          ON approval_grants_v1(grant_scope_digest, expires_at) WHERE grant_state='ACTIVE';
        CREATE INDEX IF NOT EXISTS ix_execution_intents_v1_recovery
          ON execution_intents_v1(lifecycle_state, updated_at, execution_id)
          WHERE lifecycle_state IN ('INTENT','PREPARED','STARTING','RUNNING');
        CREATE INDEX IF NOT EXISTS ix_audit_breaker_incidents_v1_unresolved
          ON audit_breaker_incidents_v1(created_at, execution_id) WHERE incident_state='UNRESOLVED';
        CREATE INDEX IF NOT EXISTS ix_scoped_process_continuations_v1_turn
          ON scoped_process_continuations_v1(session_id, turn_id);
        "#,
    )
    .execute(pool)
    .await?;
    ensure_column(
        pool,
        "execution_intents_v1",
        "effect_kind",
        "TEXT NOT NULL DEFAULT 'SANDBOX_PROCESS' CHECK(effect_kind IN ('SANDBOX_PROCESS','BROKERED_OUTPUT_APPLY'))",
    )
    .await?;
    // v0.30.2 additive column: the typed `v0.28.0` `trusted_session` binding for
    // an auto-approved scoped request. NULL for every human/team decision, so
    // existing v0.20.0 authority databases keep loading unchanged.
    ensure_column(
        pool,
        "scoped_approval_requests_v1",
        "trust_binding_json",
        "TEXT",
    )
    .await?;
    super::team_execution::install(pool).await?;
    super::team_governance::install(pool).await?;
    Ok(())
}

pub(super) async fn ensure_column(
    pool: &SqlitePool,
    table_name: &str,
    column_name: &str,
    definition: &str,
) -> Result<()> {
    let rows = sqlx::query(&format!("PRAGMA table_info({table_name})"))
        .fetch_all(pool)
        .await?;
    let exists = rows
        .iter()
        .any(|row| row.get::<&str, _>("name") == column_name);
    if !exists {
        sqlx::query(&format!(
            "ALTER TABLE {table_name} ADD COLUMN {column_name} {definition}"
        ))
        .execute(pool)
        .await?;
    }
    Ok(())
}

async fn ensure_profile_facts_owner_isolation(pool: &SqlitePool) -> Result<()> {
    use sqlx::Row;

    let columns = sqlx::query("PRAGMA table_info(profile_facts)")
        .fetch_all(pool)
        .await?;
    let has_owner_id = columns
        .iter()
        .any(|row| row.get::<&str, _>("name") == "owner_id");
    let table_sql = sqlx::query_scalar::<_, String>(
        "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'profile_facts'",
    )
    .fetch_optional(pool)
    .await?
    .unwrap_or_default();
    let has_composite_unique = table_sql.contains("UNIQUE (owner_id, profile_key)")
        || table_sql.contains("UNIQUE(owner_id, profile_key)");
    if has_owner_id && has_composite_unique {
        return Ok(());
    }

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("DROP TABLE IF EXISTS profile_facts_owner_migrated")
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        r#"
        CREATE TABLE profile_facts_owner_migrated (
            profile_fact_id TEXT PRIMARY KEY,
            owner_id TEXT NOT NULL DEFAULT '00000000-0000-0000-0000-000000000000',
            profile_key TEXT NOT NULL,
            workspace_id TEXT,
            kind TEXT NOT NULL,
            scope TEXT NOT NULL,
            state TEXT NOT NULL,
            value TEXT NOT NULL,
            explanation TEXT NOT NULL,
            confidence INTEGER NOT NULL,
            stable_evidence_count INTEGER NOT NULL,
            source_experience_ids_json TEXT NOT NULL,
            disabled_reason TEXT,
            reset_at TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            UNIQUE (owner_id, profile_key),
            CHECK (kind IN ('PREFERENCE', 'RISK', 'WORKSPACE')),
            CHECK (scope IN ('USER', 'WORKSPACE')),
            CHECK (state IN ('CANDIDATE', 'ACTIVE', 'DISABLED', 'RESET')),
            CHECK (confidence >= 0 AND confidence <= 100),
            CHECK (stable_evidence_count >= 1),
            CHECK (
                (scope = 'USER' AND workspace_id IS NULL) OR
                (scope = 'WORKSPACE' AND workspace_id IS NOT NULL)
            )
        );
        "#,
    )
    .execute(&mut *tx)
    .await?;
    let owner_expr = if has_owner_id {
        "COALESCE(NULLIF(owner_id, ''), '00000000-0000-0000-0000-000000000000')"
    } else {
        "'00000000-0000-0000-0000-000000000000'"
    };
    sqlx::query(&format!(
        r#"
        INSERT INTO profile_facts_owner_migrated (
            profile_fact_id, owner_id, profile_key, workspace_id, kind, scope, state, value,
            explanation, confidence, stable_evidence_count, source_experience_ids_json,
            disabled_reason, reset_at, created_at, updated_at
        )
        SELECT
            profile_fact_id, {owner_expr}, profile_key, workspace_id, kind, scope, state, value,
            explanation, confidence, stable_evidence_count, source_experience_ids_json,
            disabled_reason, reset_at, created_at, updated_at
        FROM profile_facts
        "#
    ))
    .execute(&mut *tx)
    .await?;
    sqlx::query("DROP TABLE profile_facts")
        .execute(&mut *tx)
        .await?;
    sqlx::query("ALTER TABLE profile_facts_owner_migrated RENAME TO profile_facts")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

async fn normalize_scheduler_lease_timestamps(pool: &SqlitePool) -> Result<()> {
    use super::session_store::{format_lease_timestamp, parse_timestamp};
    use sqlx::Row;

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    for (table, id_column) in [
        ("background_jobs", "background_job_id"),
        ("scheduled_automation_runs", "scheduled_automation_run_id"),
    ] {
        for column in ["lease_expires_at", "execution_timeout_at"] {
            let select = format!(
                "SELECT {id_column}, {column} FROM {table}
                 WHERE execution_state IN ('CLAIMED', 'EXECUTING')
                   AND (length({column}) != 30 OR substr({column}, -1) != 'Z')"
            );
            let update = format!("UPDATE {table} SET {column} = ?1 WHERE {id_column} = ?2");
            for row in sqlx::query(&select).fetch_all(&mut *tx).await? {
                let timestamp = parse_timestamp(row.try_get::<&str, _>(1)?)?;
                sqlx::query(&update)
                    .bind(format_lease_timestamp(timestamp)?)
                    .bind(row.try_get::<&str, _>(0)?)
                    .execute(&mut *tx)
                    .await?;
            }
        }
    }
    tx.commit().await?;
    Ok(())
}
