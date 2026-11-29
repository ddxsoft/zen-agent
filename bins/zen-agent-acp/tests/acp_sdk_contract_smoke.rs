use agent_client_protocol::{
    schema::{
        v1::{
            InitializeRequest, InitializeResponse, NewSessionRequest, NewSessionResponse,
            PromptRequest, PromptResponse, RequestId,
        },
        ProtocolVersion,
    },
    Agent, ConnectTo, Lines, Stdio,
};
use std::{fs, path::Path};

fn accepts_agent_transport<T: ConnectTo<Agent>>(_transport: T) {}

fn locked_version<'a>(lock: &'a str, name: &str) -> Option<&'a str> {
    let expected = format!(r#"name = "{name}""#);
    lock.split("[[package]]").find_map(|package| {
        if !package.lines().any(|line| line.trim() == expected) {
            return None;
        }
        package.lines().find_map(|line| {
            line.trim()
                .strip_prefix(r#"version = ""#)
                .and_then(|value| value.strip_suffix('"'))
        })
    })
}

#[test]
fn official_v1_role_builder_stdio_and_schema_types_compile() {
    let _wire_version = ProtocolVersion::V1;
    let _builder = Agent.builder().name("zen-agent-acp-contract");
    accepts_agent_transport(Stdio::new());
    fn assert_lines_type<T>() {}
    assert_lines_type::<
        Lines<futures::sink::Drain<String>, futures::stream::Empty<std::io::Result<String>>>,
    >();
    fn assert_type<T>() {}
    assert_type::<InitializeRequest>();
    assert_type::<InitializeResponse>();
    assert_type::<NewSessionRequest>();
    assert_type::<NewSessionResponse>();
    assert_type::<PromptRequest>();
    assert_type::<PromptResponse>();
}

#[test]
fn skill_capability_round_trips_as_optional_v1_metadata() {
    let response = zen_agent_acp::methods::initialize::handle_initialize(InitializeRequest::new(
        ProtocolVersion::V1,
    ))
    .unwrap();
    let wire = serde_json::to_value(response).unwrap();
    assert_eq!(wire["_meta"]["zen.skills.readonly"], true);
    let response: InitializeResponse = serde_json::from_value(wire).unwrap();
    assert_eq!(response.protocol_version, ProtocolVersion::V1);
}

#[test]
fn official_v1_permission_request_and_response_shapes_are_locked() {
    use agent_client_protocol::schema::v1::{
        PermissionOption, PermissionOptionKind, RequestPermissionOutcome, RequestPermissionRequest,
        RequestPermissionResponse, SelectedPermissionOutcome, ToolCallStatus, ToolCallUpdate,
        ToolCallUpdateFields,
    };

    let request = RequestPermissionRequest::new(
        "acp-1",
        ToolCallUpdate::new(
            "tool-1",
            ToolCallUpdateFields::new().status(ToolCallStatus::Pending),
        ),
        vec![
            PermissionOption::new("allow_once", "Allow once", PermissionOptionKind::AllowOnce),
            PermissionOption::new(
                "reject_once",
                "Reject once",
                PermissionOptionKind::RejectOnce,
            ),
        ],
    );
    let wire = serde_json::to_value(request).unwrap();
    assert_eq!(wire["sessionId"], "acp-1");
    assert_eq!(wire["toolCall"]["toolCallId"], "tool-1");
    assert_eq!(wire["options"][0]["kind"], "allow_once");
    assert_eq!(wire["options"][1]["kind"], "reject_once");

    let response = RequestPermissionResponse::new(RequestPermissionOutcome::Selected(
        SelectedPermissionOutcome::new("allow_once"),
    ));
    assert_eq!(
        serde_json::to_value(response).unwrap()["outcome"]["optionId"],
        "allow_once"
    );
}

#[test]
fn official_v1_cancel_is_a_typed_notification_and_cancelled_is_a_stop_reason() {
    use agent_client_protocol::schema::v1::{CancelNotification, SessionId, StopReason};

    let notification = CancelNotification::new(SessionId::new("acp-1"));
    let wire = serde_json::to_value(notification).unwrap();
    assert_eq!(wire["sessionId"], "acp-1");
    assert_eq!(
        serde_json::to_value(StopReason::Cancelled).unwrap(),
        "cancelled"
    );
}

#[test]
fn official_request_ids_preserve_numeric_and_string_wire_types() {
    assert_eq!(serde_json::to_value(RequestId::Number(7)).unwrap(), 7);
    assert_eq!(
        serde_json::to_value(RequestId::Str("fixture-id".into())).unwrap(),
        "fixture-id"
    );
}

#[test]
fn lockfile_pins_sdk_1_2_0_and_schema_1_4_0() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lock = fs::read_to_string(root.join("Cargo.lock")).expect("read Cargo.lock");
    assert_eq!(
        locked_version(&lock, "agent-client-protocol"),
        Some("1.2.0")
    );
    assert_eq!(
        locked_version(&lock, "agent-client-protocol-schema"),
        Some("1.4.0")
    );
}
