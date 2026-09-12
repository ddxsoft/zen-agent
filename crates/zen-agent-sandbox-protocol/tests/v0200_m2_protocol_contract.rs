use std::collections::BTreeMap;

use tokio::io::{AsyncWriteExt, DuplexStream};
use zen_agent_sandbox_protocol::{
    activation_request_digest, read_frame, write_frame, ActivationMode, Frame, ProtocolLimits,
    ProtocolViolation, SessionReplyTracker,
};

fn limits() -> ProtocolLimits {
    ProtocolLimits::new(64 * 1024, 1024 * 1024, 1024 * 1024, 16 * 1024 * 1024).unwrap()
}

fn activation() -> Frame {
    let argv = vec![
        "/.zen-bundle/bin/tool".to_owned(),
        "--literal;not-shell".to_owned(),
    ];
    let stdin = b"input".to_vec();
    Frame::Activate {
        request_digest: activation_request_digest(&argv, &stdin).unwrap(),
        mode: ActivationMode::OneShot,
        argv,
        working_directory: "/workspace".to_owned(),
        environment: BTreeMap::from([("MODE".to_owned(), "test".to_owned())]),
        max_output_bytes: 4096,
        ttl_ms: None,
        stdin,
    }
}

async fn fragmented_pair() -> (DuplexStream, DuplexStream) {
    tokio::io::duplex(2 * 1024 * 1024)
}

fn header_bytes(header: &[u8]) -> Vec<u8> {
    [(header.len() as u32).to_be_bytes().as_slice(), header].concat()
}

#[tokio::test]
async fn codec_handles_fragmented_and_back_to_back_frames() {
    let (mut writer, mut reader) = fragmented_pair().await;
    let first = activation();
    let second = Frame::Exchange {
        exchange_id: 1,
        timeout_ms: 1000,
        payload: Vec::new(),
    };
    let mut encoded = Vec::new();
    write_frame(&mut encoded, &first, limits()).await.unwrap();
    write_frame(&mut encoded, &second, limits()).await.unwrap();
    let task = tokio::spawn(async move {
        for chunk in encoded.chunks(3) {
            writer.write_all(chunk).await.unwrap();
        }
    });
    assert_eq!(read_frame(&mut reader, limits()).await.unwrap(), first);
    assert_eq!(read_frame(&mut reader, limits()).await.unwrap(), second);
    task.await.unwrap();
}

#[tokio::test]
async fn codec_rejects_lengths_unknown_fields_utf8_and_truncation_before_allocation() {
    for (name, bytes) in [
        ("oversized", (65_537_u32).to_be_bytes().to_vec()),
        (
            "invalid_utf8",
            [4_u32.to_be_bytes().as_slice(), &[0xff, 0xff, 0xff, 0xff]].concat(),
        ),
        (
            "truncated",
            [20_u32.to_be_bytes().as_slice(), br#"{"kind":"exit_v1"}"#].concat(),
        ),
        (
            "unknown_field",
            header_bytes(br#"{"kind":"terminate_v1","unknown":true}"#),
        ),
        ("unknown_kind", header_bytes(br#"{"kind":"future_v2"}"#)),
        (
            "duplicate_field",
            header_bytes(br#"{"kind":"exit_v1","code":0,"code":1}"#),
        ),
    ] {
        let mut cursor = std::io::Cursor::new(bytes);
        assert!(
            read_frame(&mut cursor, limits()).await.is_err(),
            "{name} was accepted"
        );
    }
}

#[tokio::test]
async fn stable_frame_names_and_golden_bytes_are_platform_independent() {
    let frames = [
        Frame::Ready {
            pid: 7,
            executable_identity:
                "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
        },
        Frame::Exchange {
            exchange_id: 1,
            timeout_ms: 5,
            payload: Vec::new(),
        },
        Frame::Stdout {
            exchange_id: Some(1),
            payload: b"o".to_vec(),
        },
        Frame::Stderr {
            exchange_id: Some(1),
            payload: b"e".to_vec(),
        },
        Frame::ReplyEnd {
            exchange_id: 1,
            truncated: false,
        },
        Frame::Exit { code: 0 },
        Frame::Terminate,
        Frame::ProtocolError {
            code: "invalid".to_owned(),
        },
    ];
    let mut bytes = Vec::new();
    for frame in frames {
        write_frame(&mut bytes, &frame, limits()).await.unwrap();
    }
    let text = String::from_utf8_lossy(&bytes);
    for kind in [
        "ready_v1",
        "exchange_v1",
        "stdout_v1",
        "stderr_v1",
        "reply_end_v1",
        "exit_v1",
        "terminate_v1",
        "protocol_error_v1",
    ] {
        assert!(text.contains(kind), "missing stable frame kind {kind}");
    }
    assert!(!bytes.contains(&b'\\'));
}

#[tokio::test]
async fn activation_and_stdio_limits_fail_closed() {
    let mut too_many = activation();
    if let Frame::Activate { argv, .. } = &mut too_many {
        *argv = (0..129).map(|index| format!("arg-{index}")).collect();
    }
    assert_eq!(
        write_frame(&mut Vec::new(), &too_many, limits())
            .await
            .unwrap_err(),
        ProtocolViolation::InvalidFrame
    );

    let oversized = Frame::Stdout {
        exchange_id: Some(1),
        payload: vec![0; 1024 * 1024 + 1],
    };
    assert!(write_frame(&mut Vec::new(), &oversized, limits())
        .await
        .is_err());

    let mut wrong_digest = activation();
    if let Frame::Activate { request_digest, .. } = &mut wrong_digest {
        *request_digest = format!("sha256:{}", "0".repeat(64));
    }
    assert_eq!(
        write_frame(&mut Vec::new(), &wrong_digest, limits())
            .await
            .unwrap_err(),
        ProtocolViolation::InvalidFrame
    );

    let mut wrong_mode = activation();
    if let Frame::Activate { mode, ttl_ms, .. } = &mut wrong_mode {
        *mode = ActivationMode::ProcessSession;
        *ttl_ms = None;
    }
    assert_eq!(
        write_frame(&mut Vec::new(), &wrong_mode, limits())
            .await
            .unwrap_err(),
        ProtocolViolation::InvalidFrame
    );
}

#[test]
fn reply_tracker_rejects_wrong_replayed_missing_and_duplicate_end_frames() {
    let mut tracker = SessionReplyTracker::new(16).unwrap();
    tracker.begin(1).unwrap();
    assert_eq!(
        tracker
            .accept(&Frame::Stdout {
                exchange_id: Some(2),
                payload: b"wrong".to_vec(),
            })
            .unwrap_err(),
        ProtocolViolation::ExchangeOrder
    );
    tracker
        .accept(&Frame::Stdout {
            exchange_id: Some(1),
            payload: b"reply".to_vec(),
        })
        .unwrap();
    assert_eq!(
        tracker.finish().unwrap_err(),
        ProtocolViolation::MissingReplyEnd
    );
    tracker
        .accept(&Frame::ReplyEnd {
            exchange_id: 1,
            truncated: false,
        })
        .unwrap();
    assert!(tracker.is_complete());
    assert_eq!(
        tracker
            .accept(&Frame::ReplyEnd {
                exchange_id: 1,
                truncated: false,
            })
            .unwrap_err(),
        ProtocolViolation::DuplicateReplyEnd
    );
    assert_eq!(
        tracker.begin(1).unwrap_err(),
        ProtocolViolation::ExchangeOrder
    );
}

#[test]
fn unsolicited_output_is_bounded_and_does_not_complete_an_exchange() {
    let mut tracker = SessionReplyTracker::new(4).unwrap();
    tracker
        .accept(&Frame::Stdout {
            exchange_id: None,
            payload: b"ping".to_vec(),
        })
        .unwrap();
    assert_eq!(tracker.take_unsolicited(), b"ping");
    assert!(!tracker.is_complete());
    assert_eq!(
        tracker
            .accept(&Frame::Stderr {
                exchange_id: None,
                payload: b"extra".to_vec(),
            })
            .unwrap_err(),
        ProtocolViolation::AggregateOutputLimit
    );
}

#[test]
fn activation_debug_output_never_contains_environment_values_or_stdin() {
    let frame = Frame::Activate {
        request_digest: format!("sha256:{}", "a".repeat(64)),
        mode: ActivationMode::OneShot,
        argv: vec!["/.zen-bundle/tool".to_owned()],
        working_directory: "/workspace".to_owned(),
        environment: BTreeMap::from([("TOKEN".to_owned(), "super-secret".to_owned())]),
        max_output_bytes: 1024,
        ttl_ms: None,
        stdin: b"private-input".to_vec(),
    };
    let debug = format!("{frame:?}");
    assert!(!debug.contains("super-secret"));
    assert!(!debug.contains("private-input"));
    assert!(debug.contains("TOKEN"));
}
