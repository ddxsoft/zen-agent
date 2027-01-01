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

    /// Opt in only if shortening a prefix or suffix cannot increase its
    /// estimated cost, including fixed metadata and any calibration.
    #[doc(hidden)]
    fn is_monotonic_for_trimming(&self) -> bool {
        false
    }

    /// The reusable seed stores uncalibrated costs. Preserve invalid inputs
    /// for planner validation rather than replacing them with a fresh count.
    #[doc(hidden)]
    fn effective_units(&self, raw_units: u32) -> u32 {
        raw_units
    }

    /// A calibrated candidate can be trimmed exactly only before rounding.
    #[doc(hidden)]
    fn calibration(&self) -> Option<(&dyn ContextUnitEstimator, u32)> {
        None
    }

    #[doc(hidden)]
    fn effective_request(&self, raw: ContextUnitEstimate) -> ContextUnitEstimate {
        let message_units = self.effective_units(raw.message_units);
        let tool_schema_units = self.effective_units(raw.tool_schema_units);
        ContextUnitEstimate {
            message_units,
            tool_schema_units,
            total_input_units: message_units
                .saturating_add(tool_schema_units)
                .saturating_add(raw.protocol_overhead_units),
            ..raw
        }
    }

    fn estimate_request(
        &self,
        request: &ChatCompletionRequest,
        protocol_overhead_units: u32,
    ) -> ContextUnitEstimate;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CharFallbackContextUnitEstimator;

#[derive(Debug, Clone)]
pub struct CalibratedContextUnitEstimator<E> {
    inner: E,
    effective_ratio_millis: u32,
}

impl<E> CalibratedContextUnitEstimator<E> {
    pub fn new(inner: E, effective_ratio_millis: u32) -> Self {
        Self {
            inner,
            effective_ratio_millis: effective_ratio_millis.max(1_000),
        }
    }
}

pub fn calibrate_optional_candidate_units(
    raw_units: u32,
    required: bool,
    effective_ratio_millis: u32,
) -> u32 {
    if required {
        raw_units
    } else {
        scale_units_ceil(raw_units, effective_ratio_millis.max(1_000))
    }
}

fn scale_units_ceil(raw_units: u32, effective_ratio_millis: u32) -> u32 {
    u64::from(raw_units)
        .checked_mul(u64::from(effective_ratio_millis))
        .map(|value| value.div_ceil(1_000))
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(u32::MAX)
}

impl CharFallbackContextUnitEstimator {
    pub fn estimate_message(&self, message: &ModelMessage) -> u32 {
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

    fn is_monotonic_for_trimming(&self) -> bool {
        true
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

impl<E> ContextUnitEstimator for CalibratedContextUnitEstimator<E>
where
    E: ContextUnitEstimator,
{
    fn revision(&self) -> u16 {
        self.inner.revision()
    }

    fn is_monotonic_for_trimming(&self) -> bool {
        self.inner.is_monotonic_for_trimming()
    }

    fn estimate_text(&self, text: &str) -> u32 {
        self.effective_units(self.inner.estimate_text(text))
    }

    fn upper_bound_for_bytes(&self, utf8_bytes: usize) -> u32 {
        self.effective_units(self.inner.upper_bound_for_bytes(utf8_bytes))
    }

    fn effective_units(&self, raw_units: u32) -> u32 {
        scale_units_ceil(raw_units, self.effective_ratio_millis)
    }

    fn calibration(&self) -> Option<(&dyn ContextUnitEstimator, u32)> {
        Some((&self.inner, self.effective_ratio_millis))
    }

    fn estimate_request(
        &self,
        request: &ChatCompletionRequest,
        protocol_overhead_units: u32,
    ) -> ContextUnitEstimate {
        self.effective_request(
            self.inner
                .estimate_request(request, protocol_overhead_units),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{CharFallbackContextUnitEstimator, ContextUnitEstimator};
    use zen_agent_domain::{ChatCompletionRequest, ModelMessage, ToolInputSchema, ToolSpec};

    #[test]
    fn char_fallback_estimator_is_revisioned_stable_and_accounts_request_parts_once() {
        let tool = ToolSpec::native(
            "native.echo",
            "Echo one value",
            ToolInputSchema::object(vec![]),
        );
        let request = ChatCompletionRequest {
            messages: vec![ModelMessage::system("abcd"), ModelMessage::user("efghijkl")],
            tools: vec![tool],
        };

        let first = CharFallbackContextUnitEstimator.estimate_request(&request, 7);
        let second = CharFallbackContextUnitEstimator.estimate_request(&request, 7);
        assert_eq!(first, second);
        assert_eq!(first.estimator_revision, 1);
        assert!(first.message_units >= 3);
        assert!(first.tool_schema_units > 0);
        assert_eq!(first.protocol_overhead_units, 7);
        assert_eq!(
            first.total_input_units,
            first
                .message_units
                .saturating_add(first.tool_schema_units)
                .saturating_add(first.protocol_overhead_units)
        );
    }

    #[test]
    fn char_fallback_estimator_saturates_without_panicking() {
        let request = ChatCompletionRequest {
            messages: vec![ModelMessage::user("x".repeat(16_384))],
            tools: vec![],
        };
        let estimate = CharFallbackContextUnitEstimator.estimate_request(&request, u32::MAX);
        assert_eq!(estimate.total_input_units, u32::MAX);
    }

    #[test]
    fn utf8_byte_upper_bound_never_underestimates_char_fallback() {
        for text in [
            "",
            "ascii",
            "太乙玄学",
            "🙂🙂🙂",
            "a太🙂z",
            "e\u{301}",
            "\0binary-like",
        ] {
            assert!(
                CharFallbackContextUnitEstimator.upper_bound_for_bytes(text.len())
                    >= CharFallbackContextUnitEstimator.estimate_text(text),
                "upper bound underestimated {text:?}"
            );
        }
    }

    #[test]
    fn utf8_byte_upper_bound_saturates_without_panicking() {
        let bound = CharFallbackContextUnitEstimator.upper_bound_for_bytes(usize::MAX);
        assert_eq!(bound, u32::MAX.saturating_add(3) / 4);
    }
}
