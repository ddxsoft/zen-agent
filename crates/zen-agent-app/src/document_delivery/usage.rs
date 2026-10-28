//! Observe existing generation events without making another provider request.
use std::collections::HashMap;
use zen_agent_domain::{
    document_delivery::{OutputGenerationUsage, OutputUsageAttempt},
    mobile_access::{AccessError, AccessResult},
    ModelAttemptIdentity, ModelCallStartedPayload, ProviderUsageRecordedPayload, RuntimeEventKind,
    RuntimeEventRecord,
};

type Counts = (Option<u64>, Option<u64>, Option<u64>);

struct Observer<'a> {
    session_id: &'a str,
    turn_id: &'a str,
    task_id: &'a str,
    attempts: Vec<OutputUsageAttempt>,
    by_id: HashMap<String, usize>,
    seen_usage: HashMap<String, Counts>,
    unattributed: bool,
}
impl<'a> Observer<'a> {
    fn new(session_id: &'a str, turn_id: &'a str, task_id: &'a str) -> Self {
        Self {
            session_id,
            turn_id,
            task_id,
            attempts: Vec::new(),
            by_id: HashMap::new(),
            seen_usage: HashMap::new(),
            unattributed: false,
        }
    }
    fn observe(&mut self, event: &RuntimeEventRecord) -> AccessResult<()> {
        if event.session_id.0.to_string() != self.session_id
            || !matches!(
                event.event_kind,
                RuntimeEventKind::ModelCallStarted | RuntimeEventKind::ProviderUsageRecorded
            )
        {
            return Ok(());
        }
        let value: serde_json::Value =
            serde_json::from_str(&event.payload_json).map_err(|_| AccessError::invalid_result())?;
        if value["task_id"].as_str() != Some(self.task_id) {
            return Ok(());
        }
        let prefix = format!("{}:model-call:", self.turn_id);
        if event.event_kind == RuntimeEventKind::ModelCallStarted {
            let start: ModelCallStartedPayload =
                serde_json::from_value(value).map_err(|_| AccessError::invalid_result())?;
            if start.model_call_id.is_empty() || start.attempt_id.is_empty() {
                // Legacy events do not identify a turn. They cannot support a total.
                self.unattributed = true;
                return Ok(());
            }
            let Some(sequence) = start.model_call_id.strip_prefix(&prefix) else {
                return Ok(());
            };
            let identity = ModelAttemptIdentity::new(
                self.turn_id,
                &start.model_call_id,
                start.attempt_no,
                start.provider_generation,
            );
            if !sequence.parse::<i64>().is_ok_and(|n| n > 0)
                || start.attempt_no == 0
                || identity.attempt_id != start.attempt_id
                || start.provider.is_empty()
                || start.model.is_empty()
            {
                return Err(AccessError::invalid_result());
            }
            if let Some(&index) = self.by_id.get(&start.attempt_id) {
                let previous = &self.attempts[index];
                if previous.provider != start.provider || previous.model != start.model {
                    return Err(AccessError::invalid_result());
                }
            } else {
                self.by_id
                    .insert(start.attempt_id.clone(), self.attempts.len());
                self.attempts.push(OutputUsageAttempt {
                    attempt_id: start.attempt_id,
                    provider: start.provider,
                    model: start.model,
                    input_tokens: None,
                    output_tokens: None,
                    total_tokens: None,
                });
            }
        } else {
            let usage: ProviderUsageRecordedPayload =
                serde_json::from_value(value).map_err(|_| AccessError::invalid_result())?;
            let Some(id) = usage.invocation_id.filter(|id| !id.is_empty()) else {
                self.unattributed = true;
                return Ok(());
            };
            if !id.starts_with(&prefix) {
                return Ok(());
            }
            let Some(&index) = self.by_id.get(&id) else {
                self.unattributed = true;
                return Ok(());
            };
            let attempt = &mut self.attempts[index];
            if attempt.provider != usage.provider || attempt.model != usage.model {
                self.unattributed = true;
                return Ok(());
            }
            let counts = (
                usage.input_tokens.map(u64::from),
                usage.output_tokens.map(u64::from),
                usage.total_tokens.map(u64::from),
            );
            if let Some(previous) = self.seen_usage.get(&id) {
                if *previous != counts {
                    self.unattributed = true;
                    attempt.input_tokens = None;
                    attempt.output_tokens = None;
                    attempt.total_tokens = None;
                }
                return Ok(());
            }
            self.seen_usage.insert(id, counts);
            (
                attempt.input_tokens,
                attempt.output_tokens,
                attempt.total_tokens,
            ) = counts;
        }
        Ok(())
    }
    fn finish(self) -> AccessResult<OutputGenerationUsage> {
        OutputGenerationUsage::from_attempts(self.attempts, self.unattributed)
    }
}

pub fn reduce_output_usage(
    events: &[RuntimeEventRecord],
    session_id: &str,
    turn_id: &str,
    task_id: &str,
) -> AccessResult<OutputGenerationUsage> {
    let mut observer = Observer::new(session_id, turn_id, task_id);
    for event in events {
        observer.observe(event)?;
    }
    observer.finish()
}

pub async fn observe_output_usage(
    app: &crate::ZenAgentApp,
    session_id: &str,
    turn_id: &str,
    task_id: &str,
) -> AccessResult<OutputGenerationUsage> {
    let mut observer = Observer::new(session_id, turn_id, task_id);
    let mut after = 0;
    loop {
        let events = app
            .architecture()
            .remote_event_page(session_id, after)
            .await
            .map_err(|_| AccessError::unavailable())?;
        let Some(last) = events.last() else {
            break;
        };
        if last.sequence_no <= after {
            return Err(AccessError::invalid_result());
        }
        for event in &events {
            observer.observe(event)?;
        }
        after = last.sequence_no;
    }
    observer.finish()
}
