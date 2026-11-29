#![cfg(feature = "personal-http")]

mod common;

use anyhow::Result;
use axum::http::StatusCode;
use common::{request, Fixture};
use serde_json::json;
use zen_agent_http::{router, HttpState};

#[tokio::test]
async fn personal_skill_use_requires_the_owner_and_a_current_confirmation() -> Result<()> {
    let fixture = Fixture::with_daily_skill_use().await?;
    let app = router(HttpState::new(fixture.service.clone()).with_app(fixture.app.clone()));
    let (status, catalog) = request(
        app.clone(),
        "GET",
        "/api/v1/skills/catalog",
        "invalid-token",
        json!(null),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{catalog}");

    let (status, session) = request(
        app.clone(),
        "POST",
        "/api/v1/sessions",
        "fixture-a",
        json!({"title": "Skills"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{session}");
    let id = session["session_id"].as_str().unwrap();
    let skill = "skill.safe-execution";
    let prepare = format!("/api/v1/sessions/{id}/skills/prepare");
    let confirm = format!("/api/v1/sessions/{id}/skills/confirm");
    let skill_body = json!({"skill_name": skill});

    let (status, denied) = request(
        app.clone(),
        "POST",
        &prepare,
        "fixture-b",
        skill_body.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{denied}");
    let (status, prepared) = request(app.clone(), "POST", &prepare, "fixture-a", skill_body).await;
    assert_eq!(status, StatusCode::OK, "{prepared}");
    let review = &prepared["review"];
    assert_eq!(review["outcome"], "confirmation_required", "{review}");
    let revision = review["expected_revision"].as_u64().unwrap();
    let proposal = review["proposal_id"].as_str().unwrap();
    let binding = json!({
        "skill_name": skill,
        "proposal_id": proposal,
        "expected_revision": revision,
    });

    let (status, confirmed) =
        request(app.clone(), "POST", &confirm, "fixture-a", binding.clone()).await;
    assert_eq!(status, StatusCode::OK, "{confirmed}");
    assert_eq!(confirmed["mutation"]["outcome"], "attached", "{confirmed}");
    let state = &confirmed["mutation"]["state"];
    assert_eq!(state["revision"], revision + 1, "{confirmed}");
    assert_eq!(
        state["active"][0]["stable_skill_name"], skill,
        "{confirmed}"
    );

    let stale_detach = format!("/api/v1/sessions/{id}/skills/{skill}?expected_revision={revision}");
    let (status, conflict) = request(
        app.clone(),
        "DELETE",
        &stale_detach,
        "fixture-a",
        json!(null),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["posture"], "revision_conflict", "{conflict}");
    assert_eq!(conflict["revision"], revision + 1, "{conflict}");

    let detach = format!(
        "/api/v1/sessions/{id}/skills/{skill}?expected_revision={}",
        revision + 1
    );
    let (status, detached) =
        request(app.clone(), "DELETE", &detach, "fixture-a", json!(null)).await;
    assert_eq!(status, StatusCode::OK, "{detached}");
    assert_eq!(detached["revision"], revision + 2, "{detached}");

    let (status, conflict) = request(app, "POST", &confirm, "fixture-a", binding).await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    let state = &conflict["mutation"]["state"];
    assert_eq!(state["revision"], revision + 2, "{conflict}");
    assert_eq!(state["active"], json!([]), "{conflict}");
    Ok(())
}
