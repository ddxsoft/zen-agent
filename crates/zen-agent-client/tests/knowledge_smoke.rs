use std::collections::BTreeMap;

use tonic::{Request, Response, Status};
use zen_agent_client::{
    check_knowledge_backend, format_client_error, inspect_knowledge_backend,
    list_knowledge_backends, search_knowledge, ClientError, KnowledgeSearchCommand,
};
use zen_agent_proto::control::{
    knowledge_control_server::{KnowledgeControl, KnowledgeControlServer},
    CheckKnowledgeBackendReply, CheckKnowledgeBackendRequest, InspectKnowledgeBackendReply,
    InspectKnowledgeBackendRequest, KnowledgeBackendCapabilitiesSnapshot,
    KnowledgeBackendDiagnosticSnapshot, KnowledgeBackendPolicySnapshot, KnowledgeBackendSnapshot,
    KnowledgeCheckEvidenceSnapshot, KnowledgeCitationSnapshot, KnowledgeConfigSourceSnapshot,
    KnowledgeHitSnapshot, KnowledgeReferenceSnapshot, KnowledgeSearchDiagnosticsSnapshot,
    KnowledgeValidationSnapshot, ListKnowledgeBackendsReply, ListKnowledgeBackendsRequest,
    SearchKnowledgeReply, SearchKnowledgeRequest,
};

#[derive(Default)]
struct FakeKnowledgeControl;

#[tonic::async_trait]
impl KnowledgeControl for FakeKnowledgeControl {
    async fn record_knowledge_feedback(
        &self,
        request: tonic::Request<zen_agent_proto::control::RecordKnowledgeFeedbackRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::RecordKnowledgeFeedbackReply>,
        tonic::Status,
    > {
        let input = request.into_inner();
        assert_eq!(input.label, "incorrect");
        assert_eq!(input.source_id.as_deref(), Some("source"));
        assert_eq!(input.content_version.as_deref(), Some("sha256-version"));
        Ok(Response::new(
            zen_agent_proto::control::RecordKnowledgeFeedbackReply {
                receipt: Some(zen_agent_proto::control::KnowledgeFeedbackReceiptSnapshot {
                    feedback_id: "cccccccc-cccc-4ccc-8ccc-cccccccccccc".into(),
                    stored: input.search_id != "unconfirmed",
                }),
            },
        ))
    }

    async fn get_knowledge_usage(
        &self,
        request: tonic::Request<zen_agent_proto::control::GetKnowledgeUsageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetKnowledgeUsageReply>, tonic::Status>
    {
        let days = request.into_inner().days;
        let mut report = zen_agent_proto::control::KnowledgeUsageReportSnapshot {
            days,
            window_start: "2026-10-23T00:00:00Z".into(),
            window_end: "2026-10-30T00:00:00Z".into(),
            searches: 2,
            consumed: 1,
            cited: 1,
            user_incorrect: 1,
            agent_observations: 2,
            sample_count: 6,
            dropped_count: 3,
            dropped_count_complete: true,
            ..Default::default()
        };
        if days == 1 {
            report.days = 99;
        }
        if days == 3 {
            report.sources = vec![
                zen_agent_proto::control::KnowledgeSourceUsageSnapshot {
                    source_id: "source".into(),
                    ..Default::default()
                };
                21
            ];
        }
        if days == 4 {
            report.window_start = "x".repeat(100);
        }
        if days == 5 {
            report
                .sources
                .push(zen_agent_proto::control::KnowledgeSourceUsageSnapshot {
                    source_id: "/private/path".into(),
                    ..Default::default()
                });
        }
        Ok(Response::new(
            zen_agent_proto::control::GetKnowledgeUsageReply {
                report: if days == 2 { None } else { Some(report) },
            },
        ))
    }

    async fn list_knowledge_backends(
        &self,
        _request: Request<ListKnowledgeBackendsRequest>,
    ) -> Result<Response<ListKnowledgeBackendsReply>, Status> {
        let mut archive = backend();
        archive.backend_id = "archive".to_owned();
        archive.display_name = "Archive".to_owned();
        Ok(Response::new(ListKnowledgeBackendsReply {
            backends: vec![backend(), archive],
            sources: vec![KnowledgeConfigSourceSnapshot {
                backend_id: Some("docs".to_owned()),
                source_scope: "workspace".to_owned(),
                source_label: "knowledge.toml".to_owned(),
                state: "selected".to_owned(),
                final_source: true,
                shadowed_sources: vec!["user".to_owned()],
                enabled: Some(true),
                required: Some(false),
                prompt_retrieval: Some("disabled".to_owned()),
                reason_code: "future.source.reason".to_owned(),
            }],
            invalid_sources: vec![KnowledgeConfigSourceSnapshot {
                backend_id: None,
                source_scope: "user".to_owned(),
                source_label: "invalid-entry".to_owned(),
                state: "invalid".to_owned(),
                final_source: false,
                shadowed_sources: Vec::new(),
                enabled: None,
                required: None,
                prompt_retrieval: None,
                reason_code: "knowledge.config.invalid".to_owned(),
            }],
            validation_errors: vec![KnowledgeValidationSnapshot {
                backend_id: None,
                reason_code: "future.validation.reason".to_owned(),
                message: "invalid entry".to_owned(),
            }],
        }))
    }

    async fn inspect_knowledge_backend(
        &self,
        request: Request<InspectKnowledgeBackendRequest>,
    ) -> Result<Response<InspectKnowledgeBackendReply>, Status> {
        let mut backend = backend();
        if request.get_ref().backend_id == "missing-id" {
            backend.backend_id.clear();
        }
        Ok(Response::new(InspectKnowledgeBackendReply {
            backend: Some(backend),
        }))
    }

    async fn check_knowledge_backend(
        &self,
        request: Request<CheckKnowledgeBackendRequest>,
    ) -> Result<Response<CheckKnowledgeBackendReply>, Status> {
        if request.get_ref().backend_id == "failure" {
            return Err(Status::internal(
                "knowledge.backend.failed token=raw-secret",
            ));
        }
        Ok(Response::new(CheckKnowledgeBackendReply {
            evidence: Some(KnowledgeCheckEvidenceSnapshot {
                backend_id: "docs".to_owned(),
                state: 91,
                reason_code: "future.reason".to_owned(),
                inspected_count: 1,
                readable_count: 1,
                failure_count: 0,
                latency_bucket: "under_10_ms".to_owned(),
                checked_at: "2026-07-28T00:00:00Z".to_owned(),
            }),
        }))
    }

    async fn search_knowledge(
        &self,
        request: Request<SearchKnowledgeRequest>,
    ) -> Result<Response<SearchKnowledgeReply>, Status> {
        let mut first = KnowledgeHitSnapshot {
            citation: Some(KnowledgeCitationSnapshot {
                reference: Some(KnowledgeReferenceSnapshot {
                    backend_id: "docs".to_owned(),
                    source_id: "guide".to_owned(),
                    document_id: "readme".to_owned(),
                    chunk_id: Some("chunk-1".to_owned()),
                    uri: None,
                    content_digest: None,
                }),
                title: "知识指南".to_owned(),
            }),
            excerpt: "Unicode 内容".to_owned(),
            backend_rank: 1,
            score_millis: Some(900),
            updated_at: None,
            metadata: BTreeMap::from([("lang".to_owned(), "zh-CN".to_owned())])
                .into_iter()
                .collect(),
        };
        match request.get_ref().query_text.as_str() {
            "missing-citation" => first.citation = None,
            "missing-reference" => first.citation.as_mut().unwrap().reference = None,
            "missing-identity" => first
                .citation
                .as_mut()
                .unwrap()
                .reference
                .as_mut()
                .unwrap()
                .document_id
                .clear(),
            "empty-title" => first.citation.as_mut().unwrap().title.clear(),
            _ => {}
        }
        let mut second = first.clone();
        if let Some(citation) = second.citation.as_mut() {
            citation.title = "附录".to_owned();
        }
        second.backend_rank = 2;
        Ok(Response::new(SearchKnowledgeReply {
            hits: vec![first, second],
            diagnostics: Some(KnowledgeSearchDiagnosticsSnapshot {
                state: "ready".to_owned(),
                reason_code: "knowledge.search.ready".to_owned(),
                configured_backend_count: 1,
                selected_backend_count: 1,
                ready_backend_count: 1,
                zero_match_backend_count: 0,
                degraded_backend_count: 0,
                timeout_backend_count: 0,
                candidate_count: 1,
                deduplicated_count: 0,
                selected_hit_count: 1,
                citation_count: 1,
                latency_bucket: "under_10_ms".to_owned(),
                backend_diagnostics: vec![KnowledgeBackendDiagnosticSnapshot {
                    backend_id: "docs".to_owned(),
                    state: "ready".to_owned(),
                    reason_code: "future.backend.reason".to_owned(),
                    candidate_count: 2,
                    selected_count: 2,
                    latency_bucket: "under_10_ms".to_owned(),
                }],
                truncated: false,
            }),
        }))
    }
}

fn backend() -> KnowledgeBackendSnapshot {
    KnowledgeBackendSnapshot {
        backend_id: "docs".to_owned(),
        display_name: "Docs".to_owned(),
        adapter_kind: "filesystem".to_owned(),
        policy: Some(KnowledgeBackendPolicySnapshot {
            enabled: true,
            required: false,
            prompt_retrieval: "disabled".to_owned(),
        }),
        source_scope: "workspace".to_owned(),
        location_label: "filesystem:authorized-root".to_owned(),
        allow_network: false,
        allow_local_process: false,
        capabilities: Some(KnowledgeBackendCapabilitiesSnapshot {
            keyword: true,
            vector: false,
            hybrid: false,
            metadata_filter: false,
            fetch: true,
            freshness: true,
            citations: true,
            max_query_bytes: 4_096,
            max_top_k: 8,
            max_result_count: 8,
            max_result_bytes: 65_536,
        }),
        source: None,
        latest_check: None,
    }
}

#[tokio::test]
async fn typed_feedback_client_validates_receipts_reports_and_inputs(
) -> Result<(), Box<dyn std::error::Error>> {
    use zen_agent_client::{
        get_knowledge_usage, record_knowledge_feedback, RecordKnowledgeFeedbackCommand,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(KnowledgeControlServer::new(FakeKnowledgeControl))
            .serve_with_incoming_shutdown(
                tokio_stream::wrappers::TcpListenerStream::new(listener),
                async {
                    let _ = stopped.await;
                },
            ),
    );
    let input = RecordKnowledgeFeedbackCommand {
        session_id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into(),
        request_id: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into(),
        search_id: "search".into(),
        source_id: Some("source".into()),
        content_version: Some("sha256-version".into()),
        label: "incorrect".into(),
    };
    assert!(
        record_knowledge_feedback(endpoint.clone(), input.clone())
            .await?
            .stored
    );
    let r = get_knowledge_usage(endpoint.clone(), input.session_id.clone(), 7).await?;
    assert_eq!(
        (
            r.searches,
            r.consumed,
            r.cited,
            r.user_incorrect,
            r.agent_observations,
            r.sample_count,
            r.dropped_count
        ),
        (2, 1, 1, 1, 2, 6, 3)
    );
    for days in 1..=5 {
        assert!(matches!(
            get_knowledge_usage(endpoint.clone(), input.session_id.clone(), days)
                .await
                .unwrap_err(),
            ClientError::InvalidResponse { .. }
        ));
    }
    let mut bad = input.clone();
    bad.search_id = "unconfirmed".into();
    assert!(matches!(
        record_knowledge_feedback(endpoint.clone(), bad)
            .await
            .unwrap_err(),
        ClientError::InvalidResponse { .. }
    ));
    for field in ["label", "version", "session", "request"] {
        let mut bad = input.clone();
        match field {
            "label" => bad.label = "user-verified".into(),
            "version" => bad.content_version = None,
            "session" => bad.session_id = "invalid".into(),
            _ => bad.request_id = "invalid".into(),
        }
        // An invalid endpoint proves these inputs are rejected before connection.
        assert!(
            matches!(record_knowledge_feedback("invalid endpoint".into(),bad).await.unwrap_err(),ClientError::RpcFailed{code,..} if code=="INVALID_ARGUMENT")
        );
    }
    let _ = stop.send(());
    server.await??;
    Ok(())
}

#[tokio::test]
async fn typed_knowledge_client_calls_all_rpcs_and_redacts_failures(
) -> Result<(), Box<dyn std::error::Error>> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let incoming = tokio_stream::wrappers::TcpListenerStream::new(listener);
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(KnowledgeControlServer::new(FakeKnowledgeControl))
            .serve_with_incoming_shutdown(incoming, async {
                let _ = shutdown_rx.await;
            })
            .await
    });

    let list = list_knowledge_backends(endpoint.clone()).await?;
    assert_eq!(list.backends[0].backend_id, "docs");
    assert_eq!(list.backends[1].backend_id, "archive");
    assert_eq!(list.backends[0].display_name, "Docs");
    assert_eq!(list.backends[0].adapter_kind, "filesystem");
    assert!(list.backends[0].enabled);
    assert!(!list.backends[0].required);
    assert_eq!(list.backends[0].prompt_retrieval, "disabled");
    assert_eq!(list.backends[0].source_scope, "workspace");
    assert_eq!(
        list.backends[0].location_label,
        "filesystem:authorized-root"
    );
    assert!(!list.backends[0].allow_network);
    assert!(!list.backends[0].allow_local_process);
    assert!(list.backends[0].capabilities.keyword);
    assert!(!list.backends[0].capabilities.vector);
    assert!(list.backends[0].capabilities.fetch);
    assert_eq!(list.backends[0].capabilities.max_query_bytes, 4_096);
    assert_eq!(list.sources[0].backend_id.as_deref(), Some("docs"));
    assert_eq!(list.sources[0].shadowed_sources, ["user"]);
    assert_eq!(list.sources[0].reason_code, "future.source.reason");
    assert_eq!(list.invalid_sources[0].backend_id, None);
    assert_eq!(list.invalid_sources[0].enabled, None);
    assert_eq!(
        list.validation_errors[0].reason_code,
        "future.validation.reason"
    );
    let inspected = inspect_knowledge_backend(endpoint.clone(), "docs".to_owned()).await?;
    assert_eq!(inspected.location_label, "filesystem:authorized-root");
    let checked = check_knowledge_backend(endpoint.clone(), "docs".to_owned()).await?;
    assert_eq!(checked.state, "unknown(91)");
    assert_eq!(checked.reason_code, "future.reason");
    let searched = search_knowledge(
        endpoint.clone(),
        KnowledgeSearchCommand {
            query_text: "知识".to_owned(),
            backend_ids: vec!["docs".to_owned()],
            source_ids: Vec::new(),
            metadata_filter: BTreeMap::new(),
            top_k: 4,
            token_budget: 256,
            timeout_ms: 500,
        },
    )
    .await?;
    assert_eq!(searched.hits[0].citation.title, "知识指南");
    assert_eq!(searched.hits[0].excerpt, "Unicode 内容");
    assert_eq!(searched.hits[0].citation.reference.uri, None);
    assert_eq!(searched.hits[0].updated_at, None);
    assert_eq!(searched.hits[1].citation.title, "附录");
    assert_eq!(searched.diagnostics.state, "ready");
    assert_eq!(searched.diagnostics.configured_backend_count, 1);
    assert_eq!(searched.diagnostics.selected_hit_count, 1);
    assert_eq!(
        searched.diagnostics.backend_diagnostics[0].reason_code,
        "future.backend.reason"
    );
    assert!(!searched.diagnostics.truncated);

    let error = check_knowledge_backend(endpoint, "failure".to_owned())
        .await
        .expect_err("fake server failure");
    assert!(matches!(error, ClientError::RpcFailed { .. }));
    let rendered = format_client_error(&error);
    assert!(rendered.contains("[REDACTED]"));
    assert!(!rendered.contains("raw-secret"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

#[tokio::test]
async fn typed_knowledge_client_rejects_missing_required_response_fields(
) -> Result<(), Box<dyn std::error::Error>> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let incoming = tokio_stream::wrappers::TcpListenerStream::new(listener);
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(KnowledgeControlServer::new(FakeKnowledgeControl))
            .serve_with_incoming_shutdown(incoming, async {
                let _ = shutdown_rx.await;
            })
            .await
    });

    let missing_backend = inspect_knowledge_backend(endpoint.clone(), "missing-id".to_owned())
        .await
        .expect_err("missing backend identity");
    assert!(matches!(
        missing_backend,
        ClientError::InvalidResponse { .. }
    ));

    for query in [
        "missing-citation",
        "missing-reference",
        "missing-identity",
        "empty-title",
    ] {
        let error = search_knowledge(
            endpoint.clone(),
            KnowledgeSearchCommand {
                query_text: query.to_owned(),
                backend_ids: vec!["docs".to_owned()],
                source_ids: Vec::new(),
                metadata_filter: BTreeMap::new(),
                top_k: 4,
                token_budget: 256,
                timeout_ms: 500,
            },
        )
        .await
        .expect_err("invalid hit must be rejected");
        assert!(
            matches!(error, ClientError::InvalidResponse { .. }),
            "unexpected error for {query}: {error:?}"
        );
    }

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}
