#[path = "support/zenkb_runtime.rs"]
mod support;
use anyhow::Result;
use serde_json::{json, Value};
use support::{http, Fixture};
use zen_agent_domain::*;
use zen_agent_ports::*;
async fn fetch(f: &Fixture, handle: &str) -> Result<Value, RetrievalError> {
    f.harness
        .fetch(
            &f.a,
            &json!({"reference_id":handle}).to_string(),
            f.http.deadline(),
            time::OffsetDateTime::now_utc(),
        )
        .await
}
fn handle(value: &Value) -> String {
    value["hits"][0]["reference_id"]
        .as_str()
        .expect("real search handle")
        .into()
}
async fn unrelated(f: &Fixture) -> Result<()> {
    f.model.0.lock().unwrap().0 = 3;
    let before = f.http.request_count();
    let result = f
        .app
        .session()
        .submit_prompt(f.b.session_id.clone(), "普通非知识任务".into())
        .await?;
    assert_eq!(result.task_lifecycle_state, "COMPLETED");
    assert_eq!(f.http.request_count(), before);
    Ok(())
}
#[tokio::test]
async fn disabled_removed_and_restored_registry_rechecks_old_handles_without_network() -> Result<()>
{
    for required in [false, true] {
        let f = Fixture::start_options("disabled", required, false, None).await?;
        let old = handle(&f.search().await?);
        for disabled in [true, false] {
            let mut registrations = f.registrations.clone();
            if disabled {
                registrations[0].descriptor.policy.enabled = false;
            } else {
                registrations.clear();
            }
            f.registry.replace(registrations);
            let before = f.http.request_count();
            assert!(fetch(&f, &old).await.is_err());
            assert_eq!(f.http.request_count(), before);
            unrelated(&f).await?;
        }
        f.registry.replace(f.registrations.clone());
        let before = f.http.request_count();
        assert_eq!(fetch(&f, &old).await?["content"], http::TEXT);
        assert_eq!(f.http.request_count(), before + 2);
        f.close().await?;
    }
    Ok(())
}
#[tokio::test]
async fn stopped_listener_and_same_instance_reconnect_never_serve_cached_body() -> Result<()> {
    for required in [false, true] {
        let mut f = Fixture::start_options("disabled", required, false, None).await?;
        let old = handle(&f.search().await?);
        f.http.stop().await?;
        let before = f.http.request_count();
        assert_eq!(
            fetch(&f, &old).await.unwrap_err().reason_code(),
            "knowledge.backend_unavailable"
        );
        assert_eq!(f.http.request_count(), before);
        unrelated(&f).await?;
        f.http.restart().await?;
        assert_eq!(fetch(&f, &old).await?["content"], http::TEXT);
        let mut rebuilt = f.registrations.clone();
        rebuilt[0].retriever = f.http.retriever_for(f.http.config.clone());
        f.registry.replace(rebuilt);
        let before = f.http.request_count();
        assert!(fetch(&f, &old).await.is_err());
        assert_eq!(f.http.request_count(), before);
        let fresh = handle(&f.search().await?);
        assert_eq!(fetch(&f, &fresh).await?["content"], http::TEXT);
        f.close().await?;
    }
    Ok(())
}
#[tokio::test]
async fn scope_trust_and_remote_key_revocation_apply_to_preexisting_handles() -> Result<()> {
    for required in [false, true] {
        let f = Fixture::start_options("disabled", required, false, None).await?;
        let old = handle(&f.search().await?);
        *f.http.credentials.scope.write().unwrap() = CredentialScope::Provider;
        let before = f.http.request_count();
        assert_eq!(
            fetch(&f, &old).await.unwrap_err().reason_code(),
            "knowledge.scope_denied"
        );
        assert_eq!(f.http.request_count(), before);
        *f.http.credentials.scope.write().unwrap() = CredentialScope::Knowledge;
        let mut policy = http::trusted_policy(&f.http.config)?;
        policy.readiness_state = ExternalSourceTrustReadinessState::Blocked;
        f.http.trust.upsert_trust_policy(policy).await?;
        assert!(fetch(&f, &old).await.is_err());
        assert_eq!(f.http.request_count(), before);
        f.http
            .trust
            .upsert_trust_policy(http::trusted_policy(&f.http.config)?)
            .await?;
        for status in [401, 403] {
            f.http.enqueue_resolve(
                status,
                http::error(if status == 401 {
                    "authentication_required"
                } else {
                    "scope_denied"
                }),
            );
            assert_eq!(
                fetch(&f, &old).await.unwrap_err().reason_code(),
                "knowledge.scope_denied"
            );
        }
        *f.http.credentials.token.write().unwrap() = Some("rotated-synthetic-client-key".into());
        assert_eq!(fetch(&f, &old).await?["content"], http::TEXT);
        assert!(f.http.requests().iter().all(|r| r.authorization_matches));
        unrelated(&f).await?;
        f.close().await?;
    }
    Ok(())
}
#[tokio::test]
async fn old_version_token_remains_exact_after_update_rotation_delete_and_mismatch() -> Result<()> {
    let f = Fixture::start().await?;
    let old = handle(&f.search().await?);
    let mut rotated = http::search_fixture();
    rotated["hits"][0]["citation"]["reference"] = json!("new-synthetic-native-token");
    f.http.enqueue_search(200, rotated);
    f.search().await?;
    let mut old_version = http::resolve_fixture();
    old_version["superseded"] = json!(true);
    old_version["current_revision_id"] = json!("77777777-7777-4777-8777-777777777777");
    f.http.enqueue_resolve(200, old_version);
    assert_eq!(fetch(&f, &old).await?["content"], http::TEXT);
    let requests = f.http.requests();
    let resolve = requests
        .iter()
        .rev()
        .find(|r| r.path == "/api/v1/citations/resolve")
        .unwrap();
    assert_eq!(resolve.body["reference"], http::citation()["reference"]);
    for (status, expected) in [
        (404, "knowledge.reference_unavailable"),
        (409, "knowledge.resource_changed"),
    ] {
        f.http.enqueue_resolve(
            status,
            http::error(if status == 404 {
                "resource_unavailable"
            } else {
                "citation_mismatch"
            }),
        );
        assert_eq!(fetch(&f, &old).await.unwrap_err().reason_code(), expected);
    }
    let mut corrupt = http::resolve_fixture();
    corrupt["text"] = json!("changed body");
    f.http.enqueue_resolve(200, corrupt);
    assert_eq!(
        fetch(&f, &old).await.unwrap_err().reason_code(),
        "knowledge.resource_changed"
    );
    assert!(f.http.requests().iter().all(|r| matches!(
        r.path.as_str(),
        "/api/v1/capabilities" | "/api/v1/search" | "/api/v1/citations/resolve"
    )));
    f.close().await
}
#[tokio::test]
async fn protocol_failures_block_dependent_automatic_context_but_other_tasks_continue() -> Result<()>
{
    for required in [false, true] {
        for kind in [
            "2.0",
            "2.1",
            "3.0",
            "3.1",
            "4.0",
            "missing",
            "wrong_type",
            "malformed",
            "oversized",
            "model_unavailable",
        ] {
            let f = Fixture::start_options("automatic", required, false, None).await?;
            let mut caps = http::capabilities_fixture();
            match kind {
                "missing" => {
                    caps.as_object_mut().unwrap().remove("contract_version");
                }
                "wrong_type" => caps["contract_version"] = json!(7),
                "malformed" => f
                    .http
                    .enqueue("/api/v1/search", http::Response::raw(200, b"{".to_vec())),
                "oversized" => f.http.enqueue(
                    "/api/v1/search",
                    http::Response::raw(200, vec![b'x'; 524289]),
                ),
                "model_unavailable" => f.http.enqueue_search(503, http::error("model_unavailable")),
                _ => caps["contract_version"] = json!(kind),
            }
            caps["unknown_optional"] = json!({"future":true});
            f.http.enqueue_capabilities(200, caps);
            let result = f
                .app
                .session()
                .submit_prompt(f.a.session_id.clone(), "质保维修".into())
                .await?;
            let success = matches!(kind, "2.0" | "2.1" | "3.0" | "3.1");
            assert_eq!(
                f.model.0.lock().unwrap().2.len(),
                if !success && required { 0 } else { 1 },
                "{kind}, required={required}"
            );
            let events = f
                .http
                .trust
                .list_session_events(&SessionId(uuid::Uuid::parse_str(&f.a.session_id)?))
                .await?;
            let e = events
                .iter()
                .find(|e| e.event_kind == RuntimeEventKind::KnowledgeRetrievalCompleted)
                .unwrap();
            let e: Value = serde_json::from_str(&e.payload_json)?;
            if !success {
                assert_eq!(e["state"], "degraded", "{kind}");
                assert_eq!(e["selected_hit_count"], 0);
            }
            if !success && required {
                assert_ne!(result.task_lifecycle_state, "COMPLETED");
            }
            // Disable only prompt retrieval for the independent operation, as a configuration reload would.
            let mut registrations = f.registrations.clone();
            for r in &mut registrations {
                r.descriptor.policy.prompt_retrieval = KnowledgePromptRetrievalPolicy::Disabled;
            }
            f.registry.replace(registrations);
            unrelated(&f).await?;
            f.close().await?;
        }
    }
    Ok(())
}
#[tokio::test]
async fn replaced_instance_requires_new_identity_and_cannot_redeem_old_session_handle() -> Result<()>
{
    let old = Fixture::start().await?;
    let old_handle = handle(&old.search().await?);
    let instance = "88888888-8888-4888-8888-888888888888";
    let mut wrong = http::capabilities_fixture();
    wrong["instance_id"] = json!(instance);
    old.http.enqueue_capabilities(200, wrong);
    assert!(fetch(&old, &old_handle).await.is_err());
    assert_eq!(
        old.http.requests().last().unwrap().path,
        "/api/v1/capabilities"
    );
    let new = Fixture::start_identity("zenkb-replacement", instance).await?;
    let before = new.http.request_count();
    assert!(fetch(&new, &old_handle).await.is_err());
    assert_eq!(new.http.request_count(), before);
    for path in [
        "/api/v1/capabilities",
        "/api/v1/search",
        "/api/v1/capabilities",
        "/api/v1/citations/resolve",
    ] {
        let value = match path {
            "/api/v1/search" => http::search_fixture(),
            "/api/v1/citations/resolve" => http::resolve_fixture(),
            _ => http::capabilities_fixture(),
        };
        let value = serde_json::from_str(&value.to_string().replace(http::INSTANCE, instance))?;
        new.http.enqueue(path, http::Response::json(200, value));
    }
    let fresh = handle(&new.search().await?);
    assert_eq!(fetch(&new, &fresh).await?["content"], http::TEXT);
    old.registry.replace(new.registrations.clone());
    let before = new.http.request_count();
    assert!(fetch(&old, &old_handle).await.is_err());
    assert_eq!(new.http.request_count(), before);
    old.close().await?;
    new.close().await
}
#[tokio::test]
async fn mixed_backends_keep_filesystem_and_explicit_source_selection_and_actual_audit(
) -> Result<()> {
    for required in [false, true] {
        let f = Fixture::start_mixed(required, false).await?;
        assert_eq!(f.registrations.len(), 2);
        f.http
            .enqueue_search(503, http::error("backend_unavailable"));
        let result = f.search().await;
        if required {
            assert!(result.is_err());
        } else {
            let result = result?;
            assert_eq!(
                result["hits"][0]["citation"]["reference"]["backend_id"],
                "fs-docs"
            );
            assert_eq!(
                result["diagnostics"]["backend_diagnostics"]
                    .as_array()
                    .unwrap()
                    .len(),
                2
            );
            let h = handle(&result);
            assert!(fetch(&f, &h).await?["content"]
                .as_str()
                .unwrap()
                .contains("FS_PRIVATE_CONTENT_2048"));
        }
        f.http
            .enqueue_search(503, http::error("backend_unavailable"));
        let result = f
            .harness
            .search_projected(
                &f.a,
                &json!({"query":support::QUERY,"backend_ids":["zenkb-local"]}).to_string(),
                f.http.deadline(),
                &tokio_util::sync::CancellationToken::new(),
                time::OffsetDateTime::now_utc(),
            )
            .await;
        if let Ok(value) = result {
            assert_eq!(value["state"], "failed");
            assert_eq!(value["hits"].as_array().unwrap().len(), 0);
        }
        f.close().await?;
    }
    let f = Fixture::start_mixed(false, true).await?;
    f.app
        .session()
        .submit_prompt(f.a.session_id.clone(), "读取资料".into())
        .await?;
    let events = f
        .http
        .trust
        .list_session_events(&SessionId(uuid::Uuid::parse_str(&f.a.session_id)?))
        .await?;
    let events = events
        .iter()
        .filter(|e| e.event_kind == RuntimeEventKind::ToolCallCompleted)
        .map(|e| serde_json::from_str::<Value>(&e.payload_json))
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["retrieval_evidence"]["provider"], "mixed");
    assert_eq!(events[1]["retrieval_evidence"]["provider"], "filesystem");
    assert!(events[1]["retrieval_evidence"]["provider_request_id"].is_null());
    f.close().await
}
#[tokio::test]
async fn failed_actual_search_tool_audit_preserves_knowledge_reason_and_actual_backend(
) -> Result<()> {
    for required in [false, true] {
        let f = Fixture::start_options("disabled", required, true, None).await?;
        f.http
            .enqueue_search(503, http::error("backend_unavailable"));
        let _ = f
            .app
            .session()
            .submit_prompt(f.a.session_id.clone(), "检索资料".into())
            .await;
        let events = f
            .http
            .trust
            .list_session_events(&SessionId(uuid::Uuid::parse_str(&f.a.session_id)?))
            .await?;
        let event = events
            .iter()
            .find(|e| e.event_kind == RuntimeEventKind::ToolCallCompleted)
            .unwrap_or_else(|| {
                panic!(
                    "missing failed receipt; event kinds: {:?}",
                    events.iter().map(|e| &e.event_kind).collect::<Vec<_>>()
                )
            });
        let event: Value = serde_json::from_str(&event.payload_json)?;
        assert_eq!(event["outcome"], "FAILED");
        assert_eq!(
            event["retrieval_evidence"]["reason_code"], "knowledge.backend_unavailable",
            "required={required}"
        );
        assert_eq!(
            event["retrieval_evidence"]["provider"], "zenkb_http",
            "required={required}"
        );
        assert_eq!(
            event["retrieval_evidence"]["provider_request_id"],
            "fixture-error"
        );
        unrelated(&f).await?;
        f.close().await?;
    }
    Ok(())
}
