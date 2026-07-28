mod support;

use std::collections::BTreeMap;

use zen_agent_cli::{
    format_knowledge_check, format_knowledge_inspect, format_knowledge_inspect_json,
    format_knowledge_list, format_knowledge_list_json, format_knowledge_search,
    format_knowledge_search_json,
};
use zen_agent_client::{
    ClientError, KnowledgeBackendDiagnosticSnapshot, KnowledgeBackendSnapshot,
    KnowledgeCapabilitiesSnapshot, KnowledgeCheckSnapshot, KnowledgeCitationSnapshot,
    KnowledgeHitSnapshot, KnowledgeListSnapshot, KnowledgeReferenceSnapshot,
    KnowledgeSearchCommand, KnowledgeSearchDiagnosticsSnapshot, KnowledgeSearchSnapshot,
    KnowledgeSourceSnapshot, KnowledgeValidationSnapshot,
};

fn capabilities() -> KnowledgeCapabilitiesSnapshot {
    KnowledgeCapabilitiesSnapshot {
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
    }
}

fn check(state: &str, reason: &str) -> KnowledgeCheckSnapshot {
    KnowledgeCheckSnapshot {
        backend_id: "docs".to_owned(),
        state: state.to_owned(),
        reason_code: reason.to_owned(),
        inspected_count: 3,
        readable_count: 2,
        failure_count: 1,
        latency_bucket: "under_10_ms".to_owned(),
        checked_at: "2026-07-28T00:00:00Z".to_owned(),
    }
}

fn backend(state: Option<&str>) -> KnowledgeBackendSnapshot {
    KnowledgeBackendSnapshot {
        backend_id: "docs".to_owned(),
        display_name: "知识\n文档".to_owned(),
        adapter_kind: "filesystem".to_owned(),
        enabled: true,
        required: false,
        prompt_retrieval: "automatic".to_owned(),
        source_scope: "workspace".to_owned(),
        location_label: format!("C:\\{}", "very-long-segment\\".repeat(20)),
        allow_network: false,
        allow_local_process: false,
        capabilities: capabilities(),
        source: Some(KnowledgeSourceSnapshot {
            backend_id: Some("docs".to_owned()),
            source_scope: "workspace".to_owned(),
            source_label: "knowledge.toml".to_owned(),
            state: "selected".to_owned(),
            final_source: true,
            shadowed_sources: vec!["user\nprofile".to_owned()],
            enabled: Some(true),
            required: Some(false),
            prompt_retrieval: Some("automatic".to_owned()),
            reason_code: "future.source.reason".to_owned(),
        }),
        latest_check: state.map(|state| check(state, "future.reason")),
    }
}

fn list(backends: Vec<KnowledgeBackendSnapshot>) -> KnowledgeListSnapshot {
    KnowledgeListSnapshot {
        backends,
        sources: Vec::new(),
        invalid_sources: Vec::new(),
        validation_errors: Vec::new(),
    }
}

fn search(hits: Vec<KnowledgeHitSnapshot>, state: &str) -> KnowledgeSearchSnapshot {
    KnowledgeSearchSnapshot {
        hits,
        diagnostics: KnowledgeSearchDiagnosticsSnapshot {
            state: state.to_owned(),
            reason_code: "future.search.reason".to_owned(),
            configured_backend_count: 1,
            selected_backend_count: 1,
            ready_backend_count: usize::from(state == "ready") as u32,
            zero_match_backend_count: usize::from(state == "zero_match") as u32,
            degraded_backend_count: usize::from(state == "degraded") as u32,
            timeout_backend_count: 0,
            candidate_count: 1,
            deduplicated_count: 0,
            selected_hit_count: 1,
            citation_count: 1,
            latency_bucket: "under_10_ms".to_owned(),
            backend_diagnostics: vec![KnowledgeBackendDiagnosticSnapshot {
                backend_id: "docs".to_owned(),
                state: state.to_owned(),
                reason_code: "future.backend.reason".to_owned(),
                candidate_count: 1,
                selected_count: 1,
                latency_bucket: "under_10_ms".to_owned(),
            }],
            truncated: false,
        },
    }
}

#[test]
fn human_renderers_cover_no_config_states_and_invalid_config() {
    assert_eq!(
        format_knowledge_list(&list(Vec::new())),
        "knowledge_backends: none configured\n"
    );

    for state in ["ready", "degraded", "blocked", "unknown(91)"] {
        let rendered = format_knowledge_list(&list(vec![backend(Some(state))]));
        assert!(rendered.contains(&format!("readiness={state}")));
        assert!(rendered.contains("reason") || rendered.contains("checked_at="));
    }

    let mut disabled = backend(None);
    disabled.enabled = false;
    disabled.prompt_retrieval = "disabled".to_owned();
    let rendered = format_knowledge_list(&list(vec![disabled]));
    assert!(rendered.contains("enabled=false"));
    assert!(rendered.contains("readiness=not_checked"));

    let invalid = KnowledgeListSnapshot {
        validation_errors: vec![KnowledgeValidationSnapshot {
            backend_id: Some("broken".to_owned()),
            reason_code: "future.invalid.reason".to_owned(),
            message: "invalid\nconfig token=raw-secret".to_owned(),
        }],
        ..list(Vec::new())
    };
    let rendered = format_knowledge_list(&invalid);
    assert!(rendered.contains("future.invalid.reason"));
    assert!(rendered.contains("message=invalid config token=[REDACTED]"));
    assert_eq!(
        rendered
            .lines()
            .filter(|line| line.contains("invalid backend="))
            .count(),
        1
    );
    assert!(!rendered.contains("raw-secret"));
}

#[test]
fn inspect_check_and_json_renderers_are_bounded_sanitized_and_typed() -> anyhow::Result<()> {
    let inspected = format_knowledge_inspect(&backend(Some("ready")));
    assert!(inspected.contains("display_name: 知识 文档"));
    assert!(inspected.contains("shadowed_sources: user profile"));
    let location = inspected
        .lines()
        .find(|line| line.starts_with("location: "))
        .expect("location line");
    assert!(location.chars().count() <= "location: ".chars().count() + 161);

    let checked = format_knowledge_check(&check("unknown(91)", "future.reason"));
    assert!(checked.contains("state: unknown(91)"));
    assert!(checked.contains("counts: inspected=3 readable=2 failed=1"));

    let json = format_knowledge_inspect_json(&backend(Some("ready")))?;
    let value = support::assert_ok_json(&json);
    assert_eq!(value["data"]["display_name"], "知识 文档");
    assert!(
        value["data"]["location_label"]
            .as_str()
            .expect("location")
            .chars()
            .count()
            <= 161
    );

    let list_json = format_knowledge_list_json(&list(vec![backend(Some("blocked"))]))?;
    assert_eq!(
        support::assert_ok_json(&list_json)["data"]["backends"][0]["latest_check"]["state"],
        "blocked"
    );
    Ok(())
}

#[test]
fn search_renderer_preserves_order_identity_unicode_and_zero_match() -> anyhow::Result<()> {
    let hit = KnowledgeHitSnapshot {
        citation: KnowledgeCitationSnapshot {
            reference: KnowledgeReferenceSnapshot {
                backend_id: "docs".to_owned(),
                source_id: "guide".to_owned(),
                document_id: "readme".to_owned(),
                chunk_id: Some("chunk-1".to_owned()),
                uri: None,
                content_digest: None,
            },
            title: "知识\n指南".to_owned(),
        },
        excerpt: format!("Unicode 内容\n{}", "x".repeat(700)),
        backend_rank: 1,
        score_millis: Some(900),
        updated_at: None,
        metadata: BTreeMap::new(),
    };
    let mut second = hit.clone();
    second.citation.title = "附录".to_owned();
    second.citation.reference.document_id = "appendix".to_owned();
    let rendered = format_knowledge_search(&search(vec![hit, second], "degraded"));
    assert!(rendered.find("1. 知识 指南").unwrap() < rendered.find("2. 附录").unwrap());
    assert!(rendered.contains("document=readme"));
    assert!(rendered.contains("state=degraded"));
    assert!(!rendered.contains('\n') || !rendered.contains("Unicode 内容\nx"));

    let zero = search(Vec::new(), "zero_match");
    let rendered = format_knowledge_search(&zero);
    assert!(rendered.contains("knowledge_hits: 0"));
    assert!(rendered.contains("state=zero_match"));
    let json = support::assert_ok_json(&format_knowledge_search_json(&zero)?);
    assert_eq!(json["data"]["hits"].as_array().unwrap().len(), 0);
    Ok(())
}

#[tokio::test]
async fn embedded_service_commands_use_typed_client_with_stable_results() -> anyhow::Result<()> {
    let (endpoint, shutdown, server) = support::spawn_test_server().await?;

    let human = zen_agent_cli::run_knowledge_list_command(endpoint.clone(), false).await?;
    assert_eq!(human, "knowledge_backends: none configured\n");
    let json = zen_agent_cli::run_knowledge_list_command(endpoint.clone(), true).await?;
    support::assert_ok_json(&json);

    let zero = zen_agent_cli::run_knowledge_search_command(
        endpoint.clone(),
        KnowledgeSearchCommand {
            query_text: "nothing configured".to_owned(),
            backend_ids: Vec::new(),
            source_ids: Vec::new(),
            metadata_filter: BTreeMap::new(),
            top_k: 8,
            token_budget: 2_048,
            timeout_ms: 2_000,
        },
        true,
    )
    .await?;
    assert_eq!(
        support::assert_ok_json(&zero)["data"]["hits"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    for error in [
        zen_agent_cli::run_knowledge_inspect_command(endpoint.clone(), "missing".to_owned(), false)
            .await
            .expect_err("missing inspect backend"),
        zen_agent_cli::run_knowledge_check_command(endpoint.clone(), "missing".to_owned(), false)
            .await
            .expect_err("missing check backend"),
    ] {
        let client = error
            .downcast_ref::<ClientError>()
            .expect("typed client error");
        assert!(matches!(client, ClientError::RpcFailed { .. }));
        assert!(!zen_agent_client::format_client_error(client).contains("raw"));
    }

    support::shutdown_test_server(shutdown, server).await
}
