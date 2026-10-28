#[path = "support/document_http.rs"]
mod common;
use common::*;
use serde_json::json;
use zen_agent_domain::document_delivery::DocumentExportPhase;

#[tokio::test]
async fn unconfigured_documents_are_disabled_without_affecting_original_readiness() {
    let f = common::delivery::fixture(true, false, false, false, false).await;
    let router = zen_agent_http::router(zen_agent_http::HttpState::new(f.content.access.clone()));
    let (_, capability) = json(
        &router,
        "GET",
        "/api/v1/capabilities",
        Some("fixture-a"),
        "",
    )
    .await;
    assert_eq!(capability["document_delivery"]["status"], "disabled");
    assert_eq!(
        request(&router, "GET", "/health/ready", None, "", None)
            .await
            .status(),
        200
    );
    let endpoint = format!("/api/v1/outputs/{}/exports", f.ready.output_id);
    assert_eq!(
        json(
            &router,
            "POST",
            &endpoint,
            Some("fixture-a"),
            &serde_json::to_string(&command()).unwrap()
        )
        .await
        .0,
        503
    );
    assert_eq!(f.worker_starts(), 0);
}

#[tokio::test]
async fn strict_commands_auth_owner_and_pending_lifecycle() {
    let (f, router) = fixture(false).await;
    let endpoint = format!("/api/v1/outputs/{}/exports", f.ready.output_id);
    assert_eq!(json(&router, "GET", &endpoint, None, "").await.0, 401);
    assert_eq!(
        json(
            &router,
            "POST",
            &endpoint,
            Some("fixture-b"),
            &serde_json::to_string(&command()).unwrap()
        )
        .await
        .0,
        404
    );
    let baseline = f.model_calls();
    for body in [
        "null".to_owned(),
        "{}".to_owned(),
        {
            let mut v = serde_json::to_value(command()).unwrap();
            v["origin"] = json!("local_interactive");
            v.to_string()
        },
        {
            let mut v = serde_json::to_value(command()).unwrap();
            v["client_export_id"] = json!("bad-id");
            v.to_string()
        },
        {
            let mut v = serde_json::to_value(command()).unwrap();
            v["layout_id"] = json!(null);
            v.to_string()
        },
    ] {
        assert_eq!(
            json(&router, "POST", &endpoint, Some("fixture-a"), &body)
                .await
                .0,
            422
        );
    }
    let cmd = serde_json::to_string(&command()).unwrap();
    let (status, accepted) = json(&router, "POST", &endpoint, Some("fixture-a"), &cmd).await;
    assert_eq!(status, 202, "{accepted}");
    let id = accepted["export_id"].as_str().unwrap();
    f.phase(id, DocumentExportPhase::AwaitingApproval).await;
    let base = format!("/api/v1/document-exports/{id}");
    assert_eq!(
        json(&router, "POST", &endpoint, Some("fixture-a"), &cmd)
            .await
            .1["export_id"],
        id
    );
    for (method, path) in [
        ("GET", base.clone()),
        ("GET", format!("{base}/file")),
        ("GET", format!("{base}/pages/1")),
        ("POST", format!("{base}/cancel")),
        ("DELETE", base.clone()),
    ] {
        assert_eq!(
            json(&router, method, &path, Some("fixture-b"), "").await.0,
            404
        );
    }
    assert_eq!(
        json(
            &router,
            "GET",
            &format!("{base}/file"),
            Some("fixture-a"),
            ""
        )
        .await
        .0,
        409
    );
    assert_eq!(
        json(&router, "DELETE", &base, Some("fixture-a"), "")
            .await
            .0,
        409
    );
    assert_eq!(
        json(
            &router,
            "POST",
            &format!("{base}/cancel"),
            Some("fixture-a"),
            "{\"extra\":true}"
        )
        .await
        .0,
        422
    );
    let (s, view) = json(&router, "GET", &base, Some("fixture-a"), "").await;
    assert_eq!(s, 200);
    assert!(view["file_url"].is_null());
    assert_eq!(view["page_urls"], json!([]));
    assert_eq!(
        json(
            &router,
            "POST",
            &format!("{base}/cancel"),
            Some("fixture-a"),
            ""
        )
        .await
        .0,
        202
    );
    f.phase(id, DocumentExportPhase::Cancelled).await;
    assert_eq!(
        json(
            &router,
            "POST",
            &format!("{base}/cancel"),
            Some("fixture-a"),
            "{}"
        )
        .await
        .0,
        200
    );
    assert_eq!(
        json(&router, "DELETE", &base, Some("fixture-a"), "")
            .await
            .0,
        204
    );
    assert_eq!(
        json(&router, "GET", &base, Some("fixture-a"), "").await.0,
        404
    );
    assert_eq!(f.model_calls(), baseline);
    assert_eq!(f.worker_starts(), 0);
    assert!(f
        .content
        .outputs
        .get_output(&f.content.principal, &f.ready.output_id)
        .await
        .is_ok());
}

#[tokio::test]
async fn ready_views_scoped_pages_and_capability_are_safe_metadata() {
    let (f, router) = fixture(true).await;
    let baseline = f.model_calls();
    let first = ready(&f, &router).await;
    let second = ready(&f, &router).await;
    let endpoint = format!("/api/v1/outputs/{}/exports", f.ready.output_id);
    let (_, page) = json(
        &router,
        "GET",
        &format!("{endpoint}?limit=1"),
        Some("fixture-a"),
        "",
    )
    .await;
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    let cursor = page["next_cursor"].as_str().unwrap();
    let (_, next) = json(
        &router,
        "GET",
        &format!("{endpoint}?limit=1&cursor={cursor}"),
        Some("fixture-a"),
        "",
    )
    .await;
    assert_ne!(page["items"][0]["export_id"], next["items"][0]["export_id"]);
    assert_eq!(
        json(
            &router,
            "GET",
            &format!("{endpoint}?limit=51"),
            Some("fixture-a"),
            ""
        )
        .await
        .0,
        422
    );
    assert_eq!(
        json(
            &router,
            "GET",
            &format!("{endpoint}?unknown=1"),
            Some("fixture-a"),
            ""
        )
        .await
        .0,
        422
    );
    let mut cmd = f.content.command.clone();
    cmd.client_output_id = uuid::Uuid::new_v4().to_string();
    let other = f
        .content
        .outputs
        .accept_output(&f.content.principal, &f.content.session_id, cmd)
        .await
        .unwrap();
    common::delivery::outputs::terminal(&f.content, &other.output_id).await;
    assert_eq!(
        json(
            &router,
            "GET",
            &format!(
                "/api/v1/outputs/{}/exports?cursor={cursor}",
                other.output_id
            ),
            Some("fixture-a"),
            ""
        )
        .await
        .0,
        422
    );
    assert_eq!(
        json(&router, "GET", &endpoint, Some("fixture-b"), "")
            .await
            .0,
        404
    );
    let (_, view) = json(
        &router,
        "GET",
        &format!("/api/v1/document-exports/{first}"),
        Some("fixture-a"),
        "",
    )
    .await;
    assert_eq!(
        view["file_url"],
        format!("/api/v1/document-exports/{first}/file")
    );
    assert_eq!(
        view["page_urls"],
        json!([format!("/api/v1/document-exports/{first}/pages/1")])
    );
    for key in [
        "input",
        "report_json",
        "sources_json",
        "owner",
        "authority",
        "manifest",
        "path",
    ] {
        assert!(view.get(key).is_none(), "{key}");
    }
    let starts = f.worker_starts();
    let (_, cap) = json(
        &router,
        "GET",
        "/api/v1/capabilities",
        Some("fixture-a"),
        "",
    )
    .await;
    assert_eq!(cap["document_delivery"]["status"], "enabled");
    assert_eq!(cap["document_delivery"]["formats"], json!(["pdf"]));
    f.engine
        .missing
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let (_, cap) = json(
        &router,
        "GET",
        "/api/v1/capabilities",
        Some("fixture-a"),
        "",
    )
    .await;
    assert_eq!(cap["document_delivery"]["status"], "setup_needed");
    assert_eq!(
        request(&router, "GET", "/health/ready", None, "", None)
            .await
            .status(),
        200
    );
    assert_eq!(f.worker_starts(), starts);
    assert_eq!(f.model_calls(), baseline + 1);
    assert_eq!(
        json(
            &router,
            "DELETE",
            &format!("/api/v1/document-exports/{second}"),
            Some("fixture-a"),
            ""
        )
        .await
        .0,
        204
    );
}
