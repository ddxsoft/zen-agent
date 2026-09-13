use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};

use anyhow::{bail, Context, Result};
use sqlx::{Row, SqlitePool};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    ApprovalGrantId, ApprovalGrantRecord, ApprovalGrantState, ApprovalRequestLifecycle,
    ApprovalScope, ApprovalTtlPolicy, AuditBreakerHealth, AuditBreakerIncidentId,
    AuditBreakerIncidentRecord, AuditIncidentState, BackendKind, ExecutionAuditState,
    ExecutionIdentity, ExecutionIntentRecord, ExecutionOrigin, GrantScope, LeaseNonce,
    LeaseOwnerToken, PreparedEvidenceRecord, RedactedApprovalSummary, ScopedApprovalRequestId,
    ScopedApprovalRequestRecord, SecurityDigest, SessionId, TaskId, MAX_APPROVAL_ACTOR_BYTES,
    MAX_APPROVAL_NOTE_BYTES, MAX_APPROVAL_REASON_CODE_BYTES,
};
use zen_agent_ports::EffectAdmissionSnapshot;

use super::schema;

const LOCAL_AUDIT_HEALTH_UNKNOWN: u8 = 0;

#[derive(Clone)]
pub struct SqliteApprovalAuthorityStore {
    pub(crate) pool: SqlitePool,
    pub(crate) ttl_policy: ApprovalTtlPolicy,
    pub(crate) local_audit_health: Arc<AtomicU8>,
}

impl SqliteApprovalAuthorityStore {
    #[doc(hidden)]
    pub async fn from_verified_pool_for_test(
        pool: SqlitePool,
        ttl_policy: ApprovalTtlPolicy,
    ) -> Result<Self> {
        let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&pool)
            .await?;
        if foreign_keys != 1 {
            bail!("approval authority requires PRAGMA foreign_keys=1");
        }
        let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&pool)
            .await?;
        if !journal_mode.eq_ignore_ascii_case("wal") {
            bail!("approval authority requires WAL journal mode");
        }
        schema::apply_v0200_authority_schema(&pool).await?;
        Ok(Self {
            pool,
            ttl_policy,
            local_audit_health: Arc::new(AtomicU8::new(LOCAL_AUDIT_HEALTH_UNKNOWN)),
        })
    }

    #[doc(hidden)]
    pub async fn load_scoped_request_row_for_test(
        &self,
        request_id: &str,
    ) -> Result<Option<ScopedApprovalRequestRecord>> {
        let row = sqlx::query("SELECT * FROM scoped_approval_requests_v1 WHERE request_id = ?")
            .bind(request_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| map_scoped_request_row(row, &self.ttl_policy))
            .transpose()
    }

    #[doc(hidden)]
    pub async fn load_grant_row_for_test(
        &self,
        grant_id: &str,
    ) -> Result<Option<ApprovalGrantRecord>> {
        let row = sqlx::query("SELECT * FROM approval_grants_v1 WHERE grant_id = ?")
            .bind(grant_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| map_grant_row(row, &self.ttl_policy))
            .transpose()
    }

    #[doc(hidden)]
    pub async fn load_execution_intent_row_for_test(
        &self,
        execution_id: &str,
    ) -> Result<Option<ExecutionIntentRecord>> {
        let row = sqlx::query("SELECT * FROM execution_intents_v1 WHERE execution_id = ?")
            .bind(execution_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(map_execution_intent_row).transpose()
    }

    #[doc(hidden)]
    pub async fn load_incident_row_for_test(
        &self,
        incident_id: &str,
    ) -> Result<Option<AuditBreakerIncidentRecord>> {
        let row = sqlx::query("SELECT * FROM audit_breaker_incidents_v1 WHERE incident_id = ?")
            .bind(incident_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(map_incident_row).transpose()
    }

    #[doc(hidden)]
    pub async fn load_effect_admission_row_for_test(
        &self,
    ) -> Result<Option<EffectAdmissionSnapshot>> {
        let row = sqlx::query("SELECT * FROM effect_audit_breaker_v1 WHERE singleton = 1")
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| map_effect_admission_row(row, 0)).transpose()
    }

    #[doc(hidden)]
    pub fn local_audit_health_for_test(&self) -> u8 {
        self.local_audit_health.load(Ordering::Acquire)
    }
}

pub(crate) fn map_scoped_request_row(
    row: sqlx::sqlite::SqliteRow,
    ttl_policy: &ApprovalTtlPolicy,
) -> Result<ScopedApprovalRequestRecord> {
    let summary_json = row.try_get::<String, _>("redacted_summary_json")?;
    let summary_wire: RedactedApprovalSummary = canonical_json(&summary_json, "approval summary")?;
    let summary = RedactedApprovalSummary::new(
        summary_wire.safe_action,
        summary_wire.argument_shape_json,
        summary_wire.mount_summary_json,
        summary_wire.network_summary_json,
        summary_wire.resource_summary_json,
        summary_wire.environment_names_json,
    )?;
    let record = ScopedApprovalRequestRecord {
        request_id: ScopedApprovalRequestId::parse(row.try_get::<&str, _>("request_id")?)?,
        requested_execution_id: ExecutionIdentity::parse(
            row.try_get::<&str, _>("requested_execution_id")?,
        )?,
        task_id: TaskId(parse_uuid(
            row.try_get::<&str, _>("task_id")?,
            "task identity",
        )?),
        session_id: SessionId(parse_uuid(
            row.try_get::<&str, _>("session_id")?,
            "session identity",
        )?),
        turn_id: row.try_get("turn_id")?,
        tool_call_id: row.try_get("tool_call_id")?,
        origin: parse_origin(row.try_get::<&str, _>("origin")?)?,
        operator_routing_identity: row.try_get("operator_routing_identity")?,
        tool_name: row.try_get("tool_name")?,
        tool_descriptor_digest: parse_digest(&row, "tool_descriptor_digest")?,
        risk_classes: canonical_json(row.try_get::<&str, _>("risk_classes_json")?, "risk classes")?,
        reason_codes: canonical_json(row.try_get::<&str, _>("reason_codes_json")?, "reason codes")?,
        summary,
        backend: parse_backend(row.try_get::<&str, _>("backend_kind")?)?,
        execution_plan_digest: parse_digest(&row, "execution_plan_digest")?,
        candidate_grant_scope_digest: optional_digest(&row, "candidate_grant_scope_digest")?,
        candidate_grant_scope_json: row.try_get("candidate_grant_scope_json")?,
        requested_scope: parse_scope(row.try_get::<&str, _>("requested_scope")?)?,
        legal_scopes: canonical_json(row.try_get::<&str, _>("legal_scopes_json")?, "legal scopes")?,
        effective_scope: row
            .try_get::<Option<String>, _>("effective_scope")?
            .map(|value| parse_scope(&value))
            .transpose()?,
        policy_revision: row.try_get("policy_revision")?,
        state: parse_request_state(row.try_get::<&str, _>("lifecycle_state")?)?,
        expires_at: parse_timestamp(row.try_get::<&str, _>("expires_at")?)?,
        decision_actor: row.try_get("decision_actor")?,
        decision_note: row.try_get("decision_note")?,
        created_at: parse_timestamp(row.try_get::<&str, _>("created_at")?)?,
        updated_at: parse_timestamp(row.try_get::<&str, _>("updated_at")?)?,
    };
    if let Some(candidate_json) = &record.candidate_grant_scope_json {
        let restored =
            GrantScope::from_persistence_json(candidate_json, record.created_at, ttl_policy)?;
        if restored.to_persistence_json()? != *candidate_json {
            bail!("candidate grant scope JSON is not canonical");
        }
    }
    record.validate(ttl_policy)?;
    Ok(record)
}

pub(crate) fn map_grant_row(
    row: sqlx::sqlite::SqliteRow,
    ttl_policy: &ApprovalTtlPolicy,
) -> Result<ApprovalGrantRecord> {
    let created_at = parse_timestamp(row.try_get::<&str, _>("created_at")?)?;
    let updated_at = parse_timestamp(row.try_get::<&str, _>("updated_at")?)?;
    if created_at > updated_at {
        bail!("grant timestamps are invalid");
    }
    let canonical_scope_json: String = row.try_get("canonical_scope_json")?;
    let scope = GrantScope::from_persistence_json(&canonical_scope_json, created_at, ttl_policy)?;
    if scope.to_persistence_json()? != canonical_scope_json {
        bail!("grant scope JSON is not canonical");
    }
    let dedicated_digest = parse_digest(&row, "grant_scope_digest")?;
    if scope.grant_scope_digest() != &dedicated_digest {
        bail!("grant scope digest column mismatch");
    }
    let expires_at = parse_timestamp(row.try_get::<&str, _>("expires_at")?)?;
    if scope.expires_at() != expires_at {
        bail!("grant expiry column mismatch");
    }
    let state = parse_grant_state(row.try_get::<&str, _>("grant_state")?)?;
    let revoked_at = optional_timestamp(&row, "revoked_at")?;
    let revocation_actor: Option<String> = row.try_get("revocation_actor")?;
    let revocation_note: Option<String> = row.try_get("revocation_note")?;
    validate_optional_text(
        "revocation actor",
        revocation_actor.as_deref(),
        MAX_APPROVAL_ACTOR_BYTES,
    )?;
    validate_optional_text(
        "revocation note",
        revocation_note.as_deref(),
        MAX_APPROVAL_NOTE_BYTES,
    )?;
    if (state == ApprovalGrantState::Revoked)
        != (revoked_at.is_some() && revocation_actor.is_some() && revocation_note.is_some())
    {
        bail!("grant revocation fields do not match state");
    }
    Ok(ApprovalGrantRecord {
        grant_id: ApprovalGrantId::parse(row.try_get::<&str, _>("grant_id")?)?,
        source_request_id: ScopedApprovalRequestId::parse(
            row.try_get::<&str, _>("source_request_id")?,
        )?,
        scope,
        state,
        use_count: nonnegative_u64(&row, "use_count")?,
        revoked_at,
        revocation_actor,
        revocation_note,
        created_at,
        updated_at,
    })
}

pub(crate) fn map_execution_intent_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<ExecutionIntentRecord> {
    let prepared_bytes: Option<Vec<u8>> = row.try_get("prepared_evidence_bytes")?;
    let prepared_digest = optional_digest(&row, "prepared_evidence_digest")?;
    let prepared_evidence = match (prepared_bytes, prepared_digest) {
        (None, None) => None,
        (Some(bytes), Some(digest)) => Some(PreparedEvidenceRecord::from_persisted_parts(
            bytes, &digest,
        )?),
        _ => bail!("prepared evidence bytes and digest must be present together"),
    };
    let grant_id = row
        .try_get::<Option<String>, _>("grant_id")?
        .map(|value| ApprovalGrantId::parse(&value))
        .transpose()?;
    let grant_scope_digest = optional_digest(&row, "grant_scope_digest")?;
    if grant_id.is_some() != grant_scope_digest.is_some() {
        bail!("execution grant identity and digest must be present together");
    }
    let state = parse_execution_state(row.try_get::<&str, _>("lifecycle_state")?)?;
    let created_at = parse_timestamp(row.try_get::<&str, _>("created_at")?)?;
    let updated_at = parse_timestamp(row.try_get::<&str, _>("updated_at")?)?;
    if created_at > updated_at {
        bail!("execution timestamps are invalid");
    }
    let final_reason_code: Option<String> = row.try_get("final_reason_code")?;
    validate_optional_text(
        "final reason code",
        final_reason_code.as_deref(),
        MAX_APPROVAL_REASON_CODE_BYTES,
    )?;
    if final_reason_code.is_some() && !state.is_terminal() {
        bail!("nonterminal execution cannot have a final reason code");
    }
    Ok(ExecutionIntentRecord {
        execution_id: ExecutionIdentity::parse(row.try_get::<&str, _>("execution_id")?)?,
        request_id: ScopedApprovalRequestId::parse(row.try_get::<&str, _>("request_id")?)?,
        grant_id,
        execution_plan_digest: parse_digest(&row, "execution_plan_digest")?,
        grant_scope_digest,
        state,
        state_revision: nonnegative_u64(&row, "state_revision")?,
        lease_nonce: LeaseNonce::parse(row.try_get::<String, _>("lease_nonce")?)?,
        owner_token: LeaseOwnerToken::parse(row.try_get::<String, _>("owner_token_secret")?)?,
        prepared_evidence,
        activation_attempted_at: optional_timestamp(&row, "activation_attempted_at")?,
        final_reason_code,
        created_at,
        updated_at,
    })
}

pub(crate) fn map_incident_row(row: sqlx::sqlite::SqliteRow) -> Result<AuditBreakerIncidentRecord> {
    let attempted_terminal_state =
        parse_execution_state(row.try_get::<&str, _>("attempted_terminal_state")?)?;
    if !attempted_terminal_state.is_terminal() {
        bail!("audit incident attempted state must be terminal");
    }
    let state = parse_incident_state(row.try_get::<&str, _>("incident_state")?)?;
    let resolved_at = optional_timestamp(&row, "resolved_at")?;
    let resolution_actor: Option<String> = row.try_get("resolution_actor")?;
    let resolution_note: Option<String> = row.try_get("resolution_note")?;
    let reason_code: String = row.try_get("reason_code")?;
    validate_text(
        "audit incident reason code",
        &reason_code,
        MAX_APPROVAL_REASON_CODE_BYTES,
    )?;
    validate_optional_text(
        "resolution actor",
        resolution_actor.as_deref(),
        MAX_APPROVAL_ACTOR_BYTES,
    )?;
    validate_optional_text(
        "resolution note",
        resolution_note.as_deref(),
        MAX_APPROVAL_NOTE_BYTES,
    )?;
    if (state == AuditIncidentState::Resolved)
        != (resolved_at.is_some() && resolution_actor.is_some() && resolution_note.is_some())
    {
        bail!("audit incident resolution fields do not match state");
    }
    Ok(AuditBreakerIncidentRecord {
        incident_id: AuditBreakerIncidentId::parse(row.try_get::<&str, _>("incident_id")?)?,
        execution_id: ExecutionIdentity::parse(row.try_get::<&str, _>("execution_id")?)?,
        attempted_terminal_state,
        reason_code,
        state,
        created_at: parse_timestamp(row.try_get::<&str, _>("created_at")?)?,
        resolved_at,
        resolution_actor,
        resolution_note,
    })
}

pub(crate) fn map_effect_admission_row(
    row: sqlx::sqlite::SqliteRow,
    unresolved_incidents: u64,
) -> Result<EffectAdmissionSnapshot> {
    let reason_code: Option<String> = row.try_get("reason_code")?;
    validate_optional_text(
        "audit breaker reason code",
        reason_code.as_deref(),
        MAX_APPROVAL_REASON_CODE_BYTES,
    )?;
    Ok(EffectAdmissionSnapshot {
        health: parse_breaker_health(row.try_get::<&str, _>("breaker_state")?)?,
        epoch: nonnegative_u64(&row, "epoch")?,
        unresolved_incidents,
        reason_code,
        updated_at: parse_timestamp(row.try_get::<&str, _>("updated_at")?)?,
    })
}

fn canonical_json<T>(value: &str, label: &str) -> Result<T>
where
    T: serde::de::DeserializeOwned + serde::Serialize,
{
    let parsed =
        serde_json::from_str::<T>(value).with_context(|| format!("invalid {label} JSON"))?;
    if serde_json::to_string(&parsed)? != value {
        bail!("{label} JSON is not canonical");
    }
    Ok(parsed)
}

fn validate_text(label: &str, value: &str, max_bytes: usize) -> Result<()> {
    if value.is_empty()
        || value.len() > max_bytes
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        bail!("{label} must be trimmed, control-free, and 1..={max_bytes} bytes");
    }
    Ok(())
}

fn validate_optional_text(label: &str, value: Option<&str>, max_bytes: usize) -> Result<()> {
    if let Some(value) = value {
        validate_text(label, value, max_bytes)?;
    }
    Ok(())
}

fn parse_uuid(value: &str, label: &str) -> Result<Uuid> {
    let parsed = Uuid::parse_str(value).with_context(|| format!("invalid {label} UUID"))?;
    if parsed.hyphenated().to_string() != value {
        bail!("{label} must be a lowercase hyphenated UUID");
    }
    Ok(parsed)
}

fn parse_digest(row: &sqlx::sqlite::SqliteRow, column: &str) -> Result<SecurityDigest> {
    SecurityDigest::parse(row.try_get::<String, _>(column)?)
}

fn optional_digest(row: &sqlx::sqlite::SqliteRow, column: &str) -> Result<Option<SecurityDigest>> {
    row.try_get::<Option<String>, _>(column)?
        .map(SecurityDigest::parse)
        .transpose()
}

fn parse_timestamp(value: &str) -> Result<OffsetDateTime> {
    let parsed = OffsetDateTime::parse(value, &Rfc3339)?;
    if parsed.format(&Rfc3339)? != value {
        bail!("timestamp is not canonical RFC3339 UTC text");
    }
    Ok(parsed)
}

fn optional_timestamp(
    row: &sqlx::sqlite::SqliteRow,
    column: &str,
) -> Result<Option<OffsetDateTime>> {
    row.try_get::<Option<String>, _>(column)?
        .map(|value| parse_timestamp(&value))
        .transpose()
}

fn nonnegative_u64(row: &sqlx::sqlite::SqliteRow, column: &str) -> Result<u64> {
    let value = row.try_get::<i64, _>(column)?;
    u64::try_from(value).with_context(|| format!("{column} must not be negative"))
}

fn parse_scope(value: &str) -> Result<ApprovalScope> {
    match value {
        "ONCE" => Ok(ApprovalScope::Once),
        "SESSION" => Ok(ApprovalScope::Session),
        "EXACT_RULE" => Ok(ApprovalScope::ExactRule),
        _ => bail!("unknown approval scope: {value}"),
    }
}

fn parse_request_state(value: &str) -> Result<ApprovalRequestLifecycle> {
    match value {
        "PENDING" => Ok(ApprovalRequestLifecycle::Pending),
        "APPROVED" => Ok(ApprovalRequestLifecycle::Approved),
        "DENIED" => Ok(ApprovalRequestLifecycle::Denied),
        "EXPIRED" => Ok(ApprovalRequestLifecycle::Expired),
        "STALE" => Ok(ApprovalRequestLifecycle::Stale),
        "ORPHANED" => Ok(ApprovalRequestLifecycle::Orphaned),
        "CONSUMED" => Ok(ApprovalRequestLifecycle::Consumed),
        _ => bail!("unknown approval request state: {value}"),
    }
}

fn parse_grant_state(value: &str) -> Result<ApprovalGrantState> {
    match value {
        "ACTIVE" => Ok(ApprovalGrantState::Active),
        "REVOKED" => Ok(ApprovalGrantState::Revoked),
        "EXPIRED" => Ok(ApprovalGrantState::Expired),
        _ => bail!("unknown approval grant state: {value}"),
    }
}

fn parse_execution_state(value: &str) -> Result<ExecutionAuditState> {
    match value {
        "INTENT" => Ok(ExecutionAuditState::Intent),
        "PREPARED" => Ok(ExecutionAuditState::Prepared),
        "STARTING" => Ok(ExecutionAuditState::Starting),
        "RUNNING" => Ok(ExecutionAuditState::Running),
        "SUCCEEDED" => Ok(ExecutionAuditState::Succeeded),
        "FAILED" => Ok(ExecutionAuditState::Failed),
        "ABORTED" => Ok(ExecutionAuditState::Aborted),
        "START_AMBIGUOUS" => Ok(ExecutionAuditState::StartAmbiguous),
        _ => bail!("unknown execution audit state: {value}"),
    }
}

fn parse_incident_state(value: &str) -> Result<AuditIncidentState> {
    match value {
        "UNRESOLVED" => Ok(AuditIncidentState::Unresolved),
        "RESOLVED" => Ok(AuditIncidentState::Resolved),
        _ => bail!("unknown audit incident state: {value}"),
    }
}

fn parse_breaker_health(value: &str) -> Result<AuditBreakerHealth> {
    match value {
        "UNKNOWN" => Ok(AuditBreakerHealth::Unknown),
        "OPEN" => Ok(AuditBreakerHealth::Open),
        "CLOSED" => Ok(AuditBreakerHealth::Closed),
        _ => bail!("unknown audit breaker state: {value}"),
    }
}

fn parse_origin(value: &str) -> Result<ExecutionOrigin> {
    match value {
        "LOCAL_INTERACTIVE" => Ok(ExecutionOrigin::LocalInteractive),
        "ACP" => Ok(ExecutionOrigin::Acp),
        "CHANNEL" => Ok(ExecutionOrigin::Channel),
        "SCHEDULER" => Ok(ExecutionOrigin::Scheduler),
        "LOCAL_EXECUTABLE" => Ok(ExecutionOrigin::LocalExecutable),
        "MCP_STDIO" => Ok(ExecutionOrigin::McpStdio),
        "REMOTE_HTTP" => Ok(ExecutionOrigin::RemoteHttp),
        "REMOTE_SSE" => Ok(ExecutionOrigin::RemoteSse),
        _ => bail!("unknown execution origin: {value}"),
    }
}

fn parse_backend(value: &str) -> Result<BackendKind> {
    match value {
        "BROKERED_IN_PROCESS" => Ok(BackendKind::BrokeredInProcess),
        "REMOTE_EGRESS" => Ok(BackendKind::RemoteEgress),
        "DOCKER" => Ok(BackendKind::Docker),
        "WINDOWS_NATIVE" => Ok(BackendKind::WindowsNative),
        "LINUX_NATIVE" => Ok(BackendKind::LinuxNative),
        "HOST_ELEVATED" => Ok(BackendKind::HostElevated),
        _ => bail!("unknown backend kind: {value}"),
    }
}
