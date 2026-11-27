use serde::Serialize;
use zen_agent_client::ClientError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCategory {
    Usage,
    Config,
    ServiceUnreachable,
    RpcProtocol,
    OperationRejected,
    ClientTimeout,
}

impl ErrorCategory {
    pub const fn exit_code(self) -> u8 {
        match self {
            Self::Usage => 2,
            Self::Config => 3,
            Self::ServiceUnreachable => 4,
            Self::RpcProtocol => 5,
            Self::OperationRejected => 6,
            Self::ClientTimeout => 7,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Usage => "usage",
            Self::Config => "config",
            Self::ServiceUnreachable => "service_unreachable",
            Self::RpcProtocol => "rpc_protocol",
            Self::OperationRejected => "operation_rejected",
            Self::ClientTimeout => "client_timeout",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CliError {
    pub category: ErrorCategory,
    pub code: String,
    pub message: String,
    /// Optional machine-readable context for the failure, omitted when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

impl std::fmt::Display for CliError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for CliError {}

impl CliError {
    fn classified(
        category: ErrorCategory,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            category,
            code: code.into(),
            message: sanitize_message(&zen_agent_client::redact_sensitive(&message.into())),
            details: None,
        }
    }

    /// Attaches structured, already-redacted context for machine readers.
    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(sanitize_json_value(&details));
        self
    }

    pub fn usage(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::classified(ErrorCategory::Usage, code, message)
    }

    pub fn rejected(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::classified(ErrorCategory::OperationRejected, code, message)
    }

    pub fn config(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::classified(ErrorCategory::Config, code, message)
    }

    pub fn protocol(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::classified(ErrorCategory::RpcProtocol, code, message)
    }

    pub fn timeout(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::classified(ErrorCategory::ClientTimeout, code, message)
    }

    pub fn cancelled() -> Self {
        Self {
            category: ErrorCategory::OperationRejected,
            code: "CLIENT_CANCELLED".to_owned(),
            message: "operation cancelled by client".to_owned(),
            details: None,
        }
    }

    pub fn output_write_failed() -> Self {
        Self {
            category: ErrorCategory::RpcProtocol,
            code: "OUTPUT_WRITE_FAILED".to_owned(),
            message: "output sink is unavailable".to_owned(),
            details: None,
        }
    }

    pub fn from_client(error: &ClientError) -> Self {
        let (category, code) = match error {
            ClientError::InvalidEndpoint { .. } => {
                (ErrorCategory::Config, "INVALID_ENDPOINT".to_owned())
            }
            ClientError::Unreachable { .. } => {
                (ErrorCategory::ServiceUnreachable, "UNREACHABLE".to_owned())
            }
            ClientError::Timeout { .. } => {
                (ErrorCategory::ClientTimeout, "CLIENT_TIMEOUT".to_owned())
            }
            ClientError::InvalidResponse { .. } => {
                (ErrorCategory::RpcProtocol, "INVALID_RESPONSE".to_owned())
            }
            ClientError::RpcFailed { code, .. } => {
                let category = match code.as_str() {
                    "UNAVAILABLE" => ErrorCategory::ServiceUnreachable,
                    "DEADLINE_EXCEEDED" => ErrorCategory::ClientTimeout,
                    "PERMISSION_DENIED"
                    | "FAILED_PRECONDITION"
                    | "APPROVAL_REJECTED"
                    | "OPERATION_REJECTED" => ErrorCategory::OperationRejected,
                    _ => ErrorCategory::RpcProtocol,
                };
                (category, code.clone())
            }
        };
        let formatted = zen_agent_client::format_client_error(error);
        let redacted = zen_agent_client::redact_sensitive(&formatted);
        Self {
            category,
            code,
            message: sanitize_message(&redacted),
            details: None,
        }
    }

    pub const fn exit_code(&self) -> u8 {
        self.category.exit_code()
    }
}

fn sanitize_message(message: &str) -> String {
    let safe = zen_agent_presentation::redact_conversation_text(message).0;
    zen_agent_client::redact_sensitive(&safe)
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

pub(crate) fn sanitize_output_text(message: &str) -> String {
    let safe = zen_agent_presentation::redact_conversation_text(message).0;
    zen_agent_client::redact_sensitive(&safe)
        .chars()
        .map(|character| {
            if character.is_control() && character != '\n' && character != '\t' {
                ' '
            } else {
                character
            }
        })
        .collect()
}

pub(crate) fn sanitize_json_value(value: &serde_json::Value) -> serde_json::Value {
    sanitize_redacted_json_value(&zen_agent_presentation::redact_conversation_json(value))
}

fn sanitize_redacted_json_value(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::String(text) => {
            serde_json::Value::String(sanitize_message(&zen_agent_client::redact_sensitive(text)))
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(sanitize_redacted_json_value).collect())
        }
        serde_json::Value::Object(fields) => serde_json::Value::Object(
            fields
                .iter()
                .map(|(key, value)| {
                    (
                        sanitize_message(&zen_agent_client::redact_sensitive(key)),
                        sanitize_redacted_json_value(value),
                    )
                })
                .collect(),
        ),
        value => value.clone(),
    }
}
