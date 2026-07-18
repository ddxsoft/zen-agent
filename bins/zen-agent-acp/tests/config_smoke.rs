use clap::Parser;
use std::time::Duration;
use zen_agent_acp::config::{
    AcpBridgeConfig, CliArgs, DEFAULT_OUTBOUND_QUEUE_CAPACITY, MAX_IN_FLIGHT_TURNS,
    MAX_JSON_MESSAGE_BYTES, MAX_PROMPT_TIMEOUT_MS, MAX_SESSIONS,
};

#[test]
fn defaults_match_the_design() {
    let args = CliArgs::try_parse_from(["zen-agent-acp"]).expect("parse defaults");
    let config = AcpBridgeConfig::try_from(args).expect("validate defaults");
    assert_eq!(config.endpoint, "http://127.0.0.1:50051");
    assert_eq!(config.prompt_timeout, Duration::from_millis(600_000));
    assert_eq!(config.writer_enqueue_timeout, Duration::from_millis(5_000));
    assert_eq!(config.shutdown_grace, Duration::from_millis(5_000));
    assert_eq!(config.max_sessions, 64);
    assert_eq!(config.max_in_flight_turns, 8);
}

#[test]
fn explicit_values_are_preserved() {
    let args = CliArgs::try_parse_from([
        "zen-agent-acp",
        "--endpoint",
        "http://127.0.0.1:61001",
        "--prompt-timeout-ms",
        "120000",
        "--writer-enqueue-timeout-ms",
        "2500",
        "--shutdown-grace-ms",
        "3000",
        "--max-sessions",
        "12",
        "--max-in-flight-turns",
        "3",
    ])
    .expect("parse explicit values");
    let config = AcpBridgeConfig::try_from(args).expect("validate explicit values");
    assert_eq!(config.endpoint, "http://127.0.0.1:61001");
    assert_eq!(config.prompt_timeout, Duration::from_millis(120_000));
    assert_eq!(config.writer_enqueue_timeout, Duration::from_millis(2_500));
    assert_eq!(config.shutdown_grace, Duration::from_millis(3_000));
    assert_eq!(config.max_sessions, 12);
    assert_eq!(config.max_in_flight_turns, 3);
}

#[test]
fn zero_values_are_rejected() {
    for argv in [
        vec!["zen-agent-acp", "--prompt-timeout-ms", "0"],
        vec!["zen-agent-acp", "--writer-enqueue-timeout-ms", "0"],
        vec!["zen-agent-acp", "--shutdown-grace-ms", "0"],
        vec!["zen-agent-acp", "--max-sessions", "0"],
        vec!["zen-agent-acp", "--max-in-flight-turns", "0"],
    ] {
        let args = CliArgs::try_parse_from(argv).expect("parse numeric syntax");
        let error = AcpBridgeConfig::try_from(args).expect_err("zero must fail");
        assert!(error.to_string().contains("must be greater than zero"));
    }
}

#[test]
fn prompt_timeout_above_thirty_minutes_is_rejected() {
    let too_large = (MAX_PROMPT_TIMEOUT_MS + 1).to_string();
    let args =
        CliArgs::try_parse_from(["zen-agent-acp", "--prompt-timeout-ms", too_large.as_str()])
            .expect("parse numeric syntax");
    let error = AcpBridgeConfig::try_from(args).expect_err("maximum must hold");
    assert_eq!(
        error.to_string(),
        "--prompt-timeout-ms must be at most 1800000"
    );
}

#[test]
fn m6_limits_default_to_the_bounded_transport_contract() {
    let args = CliArgs::try_parse_from(["zen-agent-acp"]).expect("parse defaults");
    let config = AcpBridgeConfig::try_from(args).expect("validate defaults");
    assert_eq!(config.max_sessions, MAX_SESSIONS);
    assert_eq!(config.max_in_flight_turns, MAX_IN_FLIGHT_TURNS);
    assert_eq!(
        config.transport_limits().outbound_queue_capacity,
        DEFAULT_OUTBOUND_QUEUE_CAPACITY
    );
    assert_eq!(
        config.transport_limits().max_json_message_bytes,
        MAX_JSON_MESSAGE_BYTES
    );
    assert_eq!(
        config.transport_limits().writer_enqueue_timeout,
        Duration::from_secs(5)
    );
    assert_eq!(
        config.transport_limits().shutdown_grace,
        Duration::from_secs(5)
    );
    assert!(config.validate().is_ok());
}

#[test]
fn m6_limits_reject_values_above_the_public_caps() {
    for argv in [
        vec!["zen-agent-acp", "--max-sessions", "65"],
        vec!["zen-agent-acp", "--max-in-flight-turns", "9"],
    ] {
        let args = CliArgs::try_parse_from(argv).expect("parse numeric syntax");
        assert!(AcpBridgeConfig::try_from(args).is_err());
    }
}
