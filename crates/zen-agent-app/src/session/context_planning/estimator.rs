use zen_agent_domain::{ChatCompletionRequest, ModelMessage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextUnitEstimate {
    pub estimator_revision: u16,
    pub message_units: u32,
    pub tool_schema_units: u32,
    pub protocol_overhead_units: u32,
    pub total_input_units: u32,
}

pub trait ContextUnitEstimator: Send + Sync {
    fn revision(&self) -> u16;
    fn estimate_text(&self, text: &str) -> u32;
    fn upper_bound_for_bytes(&self, utf8_bytes: usize) -> u32;
    fn estimate_request(
        &self,
        request: &ChatCompletionRequest,
        protocol_overhead_units: u32,
    ) -> ContextUnitEstimate;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CharFallbackContextUnitEstimator;

impl CharFallbackContextUnitEstimator {
    fn estimate_message(&self, message: &ModelMessage) -> u32 {
        let tool_call_units = message.tool_calls.iter().fold(0_u32, |total, call| {
            total
                .saturating_add(self.estimate_text(&call.tool_call_id))
                .saturating_add(self.estimate_text(&call.tool_name))
                .saturating_add(self.estimate_text(&call.arguments_json))
        });
        self.estimate_text(&message.content)
            .saturating_add(
                message
                    .tool_call_id
                    .as_deref()
                    .map_or(0, |value| self.estimate_text(value)),
            )
            .saturating_add(
                message
                    .tool_name
                    .as_deref()
                    .map_or(0, |value| self.estimate_text(value)),
            )
            .saturating_add(tool_call_units)
    }
}

impl ContextUnitEstimator for CharFallbackContextUnitEstimator {
    fn revision(&self) -> u16 {
        1
    }

    fn estimate_text(&self, text: &str) -> u32 {
        let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        chars.saturating_add(3) / 4
    }

    fn upper_bound_for_bytes(&self, utf8_bytes: usize) -> u32 {
        let bytes = u32::try_from(utf8_bytes).unwrap_or(u32::MAX);
        bytes.saturating_add(3) / 4
    }

    fn estimate_request(
        &self,
        request: &ChatCompletionRequest,
        protocol_overhead_units: u32,
    ) -> ContextUnitEstimate {
        let message_units = request.messages.iter().fold(0_u32, |total, message| {
            total.saturating_add(self.estimate_message(message))
        });
        let tool_schema_json = serde_json::to_string(&request.tools).unwrap_or_default();
        let tool_schema_units = self.estimate_text(&tool_schema_json);
        let total_input_units = message_units
            .saturating_add(tool_schema_units)
            .saturating_add(protocol_overhead_units);
        ContextUnitEstimate {
            estimator_revision: self.revision(),
            message_units,
            tool_schema_units,
            protocol_overhead_units,
            total_input_units,
        }
    }
}
