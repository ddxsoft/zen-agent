use clap::Parser;
use zen_agent_cli::args::Cli;

#[test]
fn feedback_and_usage_have_explicit_authority_free_cli_flags() {
    let valid = [
        "zen",
        "knowledge",
        "feedback",
        "--session",
        "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        "--search-id",
        "search",
        "--request-id",
        "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
        "--label",
        "useful",
        "--json",
    ];
    assert!(Cli::try_parse_from(valid).is_ok());
    let mut invalid = valid.to_vec();
    invalid[10] = "user-verified";
    assert!(Cli::try_parse_from(invalid).is_err());
    let mut forged = valid.to_vec();
    forged.extend(["--origin", "UserFeedback"]);
    assert!(Cli::try_parse_from(forged).is_err());
    assert!(Cli::try_parse_from([
        "zen",
        "knowledge",
        "usage-report",
        "--session",
        "session",
        "--days",
        "31"
    ])
    .is_err());
}

#[test]
fn missing_correctness_version_is_rejected_by_real_cli_without_connecting() -> anyhow::Result<()> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
        .args([
            "--endpoint",
            &endpoint,
            "knowledge",
            "feedback",
            "--session",
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "--search-id",
            "search",
            "--request-id",
            "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            "--label",
            "incorrect",
            "--json",
        ])
        .output()?;
    assert!(!output.status.success());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(text.contains("INVALID_ARGUMENT"), "{text}");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
        .args([
            "--endpoint",
            &endpoint,
            "knowledge",
            "feedback",
            "--session",
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "--search-id",
            "search",
            "--request-id",
            "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            "--label",
            "user-verified",
        ])
        .output()?;
    assert!(!output.status.success());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("invalid value"));
    Ok(())
}

// Wire-only fixture: the production authorization and persistence chain is
// exercised separately by the service product tests.
struct FeedbackWire;
#[tonic::async_trait]
impl zen_agent_proto::control::knowledge_control_server::KnowledgeControl for FeedbackWire {
    async fn list_knowledge_backends(
        &self,
        _: tonic::Request<zen_agent_proto::control::ListKnowledgeBackendsRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ListKnowledgeBackendsReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented("unused"))
    }
    async fn inspect_knowledge_backend(
        &self,
        _: tonic::Request<zen_agent_proto::control::InspectKnowledgeBackendRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::InspectKnowledgeBackendReply>,
        tonic::Status,
    > {
        Err(tonic::Status::unimplemented("unused"))
    }
    async fn check_knowledge_backend(
        &self,
        _: tonic::Request<zen_agent_proto::control::CheckKnowledgeBackendRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::CheckKnowledgeBackendReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented("unused"))
    }
    async fn search_knowledge(
        &self,
        _: tonic::Request<zen_agent_proto::control::SearchKnowledgeRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::SearchKnowledgeReply>, tonic::Status>
    {
        Err(tonic::Status::unimplemented("unused"))
    }
    async fn record_knowledge_feedback(
        &self,
        request: tonic::Request<zen_agent_proto::control::RecordKnowledgeFeedbackRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::RecordKnowledgeFeedbackReply>,
        tonic::Status,
    > {
        let input = request.into_inner();
        assert_eq!(input.label, "useful");
        assert_eq!(input.search_id, "search");
        Ok(tonic::Response::new(
            zen_agent_proto::control::RecordKnowledgeFeedbackReply {
                receipt: Some(zen_agent_proto::control::KnowledgeFeedbackReceiptSnapshot {
                    feedback_id: "cccccccc-cccc-4ccc-8ccc-cccccccccccc".into(),
                    stored: true,
                }),
            },
        ))
    }
    async fn get_knowledge_usage(
        &self,
        request: tonic::Request<zen_agent_proto::control::GetKnowledgeUsageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetKnowledgeUsageReply>, tonic::Status>
    {
        Ok(tonic::Response::new(
            zen_agent_proto::control::GetKnowledgeUsageReply {
                report: Some(zen_agent_proto::control::KnowledgeUsageReportSnapshot {
                    days: request.into_inner().days,
                    window_start: "2026-10-23T00:00:00Z".into(),
                    window_end: "2026-10-30T00:00:00Z".into(),
                    sample_count: 3,
                    consumed: 1,
                    cited: 1,
                    user_incorrect: 1,
                    ..Default::default()
                }),
            },
        ))
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_cli_feedback_and_report_emit_typed_json() -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(
                zen_agent_proto::control::knowledge_control_server::KnowledgeControlServer::new(
                    FeedbackWire,
                ),
            )
            .serve_with_incoming_shutdown(
                tokio_stream::wrappers::TcpListenerStream::new(listener),
                async {
                    let _ = stopped.await;
                },
            ),
    );
    for action in ["feedback", "usage-report"] {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_zen"));
        command.args([
            "--endpoint",
            &endpoint,
            "knowledge",
            action,
            "--session",
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "--json",
        ]);
        if action == "feedback" {
            command.args([
                "--search-id",
                "search",
                "--request-id",
                "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
                "--label",
                "useful",
            ]);
        }
        let output = command.output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(value["ok"], true, "{value}");
        if action == "feedback" {
            assert_eq!(value["data"]["stored"], true);
        } else {
            assert_eq!(value["data"]["sample_count"], 3);
            assert_eq!(value["data"]["user_incorrect"], 1);
            assert!(!value.to_string().contains("accuracy"));
        }
    }
    let _ = stop.send(());
    server.await??;
    Ok(())
}
