use serde_json::json;
use zen_agent_cli::dispatch::{CommandOutcome, CommandPayload, CompletionKind, ErrorCategory};
use zen_agent_cli::output::CliError;
use zen_agent_client::ClientError;

fn payload() -> CommandPayload {
    CommandPayload {
        data: json!({"value": "safe"}),
        human: "safe\n".to_owned(),
        plain: "safe\n".to_owned(),
    }
}

fn assert_mapping(error: ClientError, category: ErrorCategory, code: &str, exit: u8) {
    let mapped = CliError::from_client(&error);
    assert_eq!(mapped.category, category);
    assert_eq!(mapped.code, code);
    assert_eq!(mapped.exit_code(), exit);
}

#[test]
fn client_errors_map_to_stable_category_code_and_exit() {
    assert_mapping(
        ClientError::InvalidEndpoint {
            endpoint: "not-an-endpoint".to_owned(),
            reason: "invalid URI".to_owned(),
        },
        ErrorCategory::Config,
        "INVALID_ENDPOINT",
        3,
    );
    assert_mapping(
        ClientError::Unreachable {
            endpoint: "http://127.0.0.1:1".to_owned(),
        },
        ErrorCategory::ServiceUnreachable,
        "UNREACHABLE",
        4,
    );
    assert_mapping(
        ClientError::InvalidResponse {
            message: "missing field".to_owned(),
        },
        ErrorCategory::RpcProtocol,
        "INVALID_RESPONSE",
        5,
    );
    assert_mapping(
        ClientError::RpcFailed {
            code: "PERMISSION_DENIED".to_owned(),
            message: "approval rejected".to_owned(),
        },
        ErrorCategory::OperationRejected,
        "PERMISSION_DENIED",
        6,
    );
    assert_mapping(
        ClientError::Timeout {
            endpoint: "http://127.0.0.1:1".to_owned(),
        },
        ErrorCategory::ClientTimeout,
        "CLIENT_TIMEOUT",
        7,
    );
}

#[test]
fn rpc_status_overrides_and_unknown_fallback_are_stable() {
    for (code, category, exit) in [
        ("UNAVAILABLE", ErrorCategory::ServiceUnreachable, 4),
        ("DEADLINE_EXCEEDED", ErrorCategory::ClientTimeout, 7),
        ("FAILED_PRECONDITION", ErrorCategory::OperationRejected, 6),
        ("APPROVAL_REJECTED", ErrorCategory::OperationRejected, 6),
        ("OPERATION_REJECTED", ErrorCategory::OperationRejected, 6),
        ("UNKNOWN_RECOVERABLE", ErrorCategory::RpcProtocol, 5),
    ] {
        assert_mapping(
            ClientError::RpcFailed {
                code: code.to_owned(),
                message: "safe".to_owned(),
            },
            category,
            code,
            exit,
        );
    }
}

#[test]
fn real_rpc_statuses_preserve_protocol_codes_and_exit_categories() {
    for (wire, category, symbol, exit) in [
        (
            tonic::Code::Unavailable,
            ErrorCategory::ServiceUnreachable,
            "UNAVAILABLE",
            4,
        ),
        (
            tonic::Code::DeadlineExceeded,
            ErrorCategory::ClientTimeout,
            "DEADLINE_EXCEEDED",
            7,
        ),
        (
            tonic::Code::PermissionDenied,
            ErrorCategory::OperationRejected,
            "PERMISSION_DENIED",
            6,
        ),
        (
            tonic::Code::FailedPrecondition,
            ErrorCategory::OperationRejected,
            "FAILED_PRECONDITION",
            6,
        ),
        (
            tonic::Code::Internal,
            ErrorCategory::RpcProtocol,
            "INTERNAL",
            5,
        ),
    ] {
        assert_mapping(
            zen_agent_client::map_status(tonic::Status::new(wire, "safe")),
            category,
            symbol,
            exit,
        );
    }
}

#[test]
fn usage_cancellation_and_sink_errors_use_frozen_contract() {
    let usage = CliError::usage("EMPTY_INPUT", "input is required");
    assert_eq!(usage.category, ErrorCategory::Usage);
    assert_eq!(usage.exit_code(), 2);

    let cancelled = CliError::cancelled();
    assert_eq!(cancelled.category, ErrorCategory::OperationRejected);
    assert_eq!(cancelled.code, "CLIENT_CANCELLED");
    assert_eq!(cancelled.exit_code(), 6);

    let sink = CliError::output_write_failed();
    assert_eq!(sink.category, ErrorCategory::RpcProtocol);
    assert_eq!(sink.code, "OUTPUT_WRITE_FAILED");
    assert_eq!(sink.exit_code(), 5);
}

#[test]
fn duplicate_is_success_exit_zero() {
    let duplicate = CommandOutcome::duplicate(payload());
    assert_eq!(duplicate.completion, CompletionKind::Duplicate);
    assert_eq!(duplicate.exit_code(), 0);
    assert!(duplicate.events.is_empty());
}

#[test]
fn mapped_messages_are_redacted() {
    let error = ClientError::RpcFailed {
        code: "INTERNAL".to_owned(),
        message: "authorization: Bearer secret-token\u{1b}[31m".to_owned(),
    };
    let mapped = CliError::from_client(&error);
    assert!(
        !mapped.message.contains("secret-token"),
        "{}",
        mapped.message
    );
    assert!(!mapped.message.contains('\u{1b}'), "{}", mapped.message);
}
