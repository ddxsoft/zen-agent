use crate::snapshots::{AssistantDeltaSnapshot, RuntimeEventPayloadError, RuntimeEventSnapshot};

impl RuntimeEventSnapshot {
    pub fn parse_subagent_review(&self) -> Result<serde_json::Value, RuntimeEventPayloadError> {
        if self.event_type != "subagent.spawn.requested" {
            return Err(RuntimeEventPayloadError::Malformed);
        }
        parse_payload_object(&self.payload_json)
    }

    pub fn parse_task_transition(
        &self,
    ) -> Result<(String, String, String, String), RuntimeEventPayloadError> {
        task_transition(self)
    }
    pub fn parse_tool_identity(&self) -> Result<(String, String), RuntimeEventPayloadError> {
        tool_identity(self)
    }
    pub fn parse_tool_failure_reason(&self) -> String {
        tool_failure_reason(&self.payload_json)
    }
    pub fn parse_assistant_completion(&self) -> Option<AssistantDeltaSnapshot> {
        let payload = serde_json::from_str::<serde_json::Value>(&self.payload_json).ok()?;
        let text = payload
            .get("assistant_text")?
            .as_str()
            .filter(|text| !text.is_empty())?;
        let stream_id = payload
            .get("turn_id")
            .and_then(serde_json::Value::as_str)
            .filter(|id| !id.is_empty())
            .or_else(|| payload.get("task_id").and_then(serde_json::Value::as_str))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("completed-{}", self.sequence_no));
        Some(AssistantDeltaSnapshot {
            accumulated_text: text.to_owned(),
            stream_id,
        })
    }
}
fn task_transition(
    event: &RuntimeEventSnapshot,
) -> Result<(String, String, String, String), RuntimeEventPayloadError> {
    let payload = parse_payload_object(&event.payload_json)?;
    Ok((
        required_json_string(&payload, "task_id")?,
        required_json_string(&payload, "from_state")?,
        required_json_string(&payload, "to_state")?,
        payload
            .get("reason")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    ))
}

fn tool_identity(
    event: &RuntimeEventSnapshot,
) -> Result<(String, String), RuntimeEventPayloadError> {
    let payload = parse_payload_object(&event.payload_json)?;
    Ok((
        required_json_string(&payload, "tool_call_id")?,
        required_json_string(&payload, "tool_name")?,
    ))
}

fn required_json_string(
    payload: &serde_json::Value,
    key: &'static str,
) -> Result<String, RuntimeEventPayloadError> {
    payload
        .get(key)
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
        .ok_or(RuntimeEventPayloadError::MissingField(key))
}

fn parse_payload_object(json: &str) -> Result<serde_json::Value, RuntimeEventPayloadError> {
    let payload = serde_json::from_str::<serde_json::Value>(json)
        .map_err(|_| RuntimeEventPayloadError::Malformed)?;
    if !payload.is_object() {
        return Err(RuntimeEventPayloadError::Malformed);
    }
    Ok(payload)
}

fn tool_failure_reason(payload_json: &str) -> String {
    let safe_code = serde_json::from_str::<serde_json::Value>(payload_json)
        .ok()
        .and_then(|payload| {
            payload
                .get("output_projection_json")
                .and_then(serde_json::Value::as_str)
                .and_then(|projection| serde_json::from_str::<serde_json::Value>(projection).ok())
        })
        .and_then(|projection| {
            ["error", "reason", "code"]
                .into_iter()
                .filter_map(|key| projection.get(key).and_then(serde_json::Value::as_str))
                .find(|code| {
                    matches!(
                        *code,
                        "sandbox.approval_expired"
                            | "sandbox.audit_unavailable"
                            | "sandbox.backend_unavailable"
                            | "sandbox.capability_mismatch"
                            | "sandbox.execution_plan_stale"
                            | "sandbox.filesystem_escape"
                            | "sandbox.image_stale"
                            | "sandbox.image_unavailable"
                            | "sandbox.lease_state_invalid"
                            | "sandbox.network_denied"
                            | "sandbox.output_apply_ambiguous"
                            | "sandbox.output_apply_conflict"
                            | "sandbox.output_limit_exceeded"
                            | "sandbox.reconcile_failed"
                            | "sandbox.resource_identity_changed"
                            | "sandbox.session_expired"
                            | "sandbox.start_ambiguous"
                            | "sandbox.termination_failed"
                    )
                })
                .map(str::to_owned)
        });
    safe_code.unwrap_or_else(|| "tool execution failed".to_owned())
}
