mod common;
#[path = "../../zen-agent-app/tests/remote_common/mod.rs"]
mod remote_common;
use anyhow::Result;
use remote_common::*;
use serde_json::json;
#[tokio::test]
async fn history_pages_count_messages_without_skipping_half_a_turn() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    for id in ["one", "two", "three"] {
        let r = f
            .service
            .remote_sessions()
            .accept_message(&f.principal(), &s.session_id, message(id))
            .await?;
        f.terminal(&s.session_id, &r.turn_id).await?;
    }
    let router = zen_agent_http::router(zen_agent_http::HttpState::new(f.service.clone()));
    let mut cursor = None;
    let mut messages = vec![];
    loop {
        let path = format!(
            "/api/v1/sessions/{}/messages?limit=1{}",
            s.session_id,
            cursor
                .as_ref()
                .map(|c: &String| format!("&cursor={c}"))
                .unwrap_or_default()
        );
        let (status, body) =
            common::request(router.clone(), "GET", &path, "fixture-a", json!(null)).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"].as_array().unwrap().len(), 1);
        let item = body["items"][0].clone();
        assert!(uuid::Uuid::parse_str(item["message_id"].as_str().unwrap()).is_ok());
        assert_eq!(item.as_object().unwrap().len(), 6);
        messages.push(item);
        cursor = body["next_cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
        assert!(messages.len() < 10);
    }
    assert_eq!(messages.len(), 6);
    let ids = messages
        .iter()
        .map(|m| m["message_id"].as_str().unwrap())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(ids.len(), 6);
    assert_eq!(
        messages
            .iter()
            .filter(|m| m["role"] == "assistant"
                && m["text"] == "fixture final answer"
                && m["status"] == "final")
            .count(),
        3
    );
    let raw = serde_json::to_string(&messages)?;
    for hidden in [
        "system",
        "authorization_root",
        "provider",
        "fixture-private-credential",
        "prompt_mode",
    ] {
        assert!(!raw.contains(hidden));
    }
    Ok(())
}
#[tokio::test]
async fn history_cursors_are_bound_to_owner_and_session() -> Result<()> {
    let f = Fixture::new().await?;
    let a = f.session().await?;
    let b = f.session().await?;
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &a.session_id, message("one"))
        .await?;
    f.terminal(&a.session_id, &r.turn_id).await?;
    let page = f
        .service
        .remote_sessions()
        .history(
            &f.principal(),
            &a.session_id,
            &zen_agent_domain::mobile_access::PageQuery::new(1, None, None)?,
        )
        .await?;
    let query = zen_agent_domain::mobile_access::PageQuery::new(1, page.next_cursor, None)?;
    assert_eq!(
        f.service
            .remote_sessions()
            .history(&f.principal(), &b.session_id, &query)
            .await
            .unwrap_err()
            .status,
        422
    );
    Ok(())
}
#[tokio::test]
async fn failed_access_terminal_commit_does_not_publish_core_success() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.access_sql("CREATE TRIGGER fail_success BEFORE UPDATE ON message_admissions WHEN NEW.status='succeeded' BEGIN SELECT RAISE(ABORT,'fixture'); END").await?;
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("one"))
        .await?;
    f.terminal(&s.session_id, &r.turn_id).await?;
    let page = f
        .service
        .remote_sessions()
        .history(
            &f.principal(),
            &s.session_id,
            &zen_agent_domain::mobile_access::PageQuery::default(),
        )
        .await?;
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].role, "user");
    Ok(())
}

#[tokio::test]
async fn history_uses_original_user_text_instead_of_assembled_snapshot_context() -> Result<()> {
    use zen_agent_domain::mobile_access::*;
    let f = Fixture::new().await?;
    let s = f.session().await?;
    let receipt = f
        .service
        .call_tool(
            &f.principal(),
            ToolCallCommand {
                tool_binding_id: "echo".into(),
                request_id: "context".into(),
                arguments: json!({}),
            },
        )
        .await?;
    let artifact = f
        .service
        .save_artifact(
            &f.principal(),
            &SaveArtifactCommand {
                source_result_id: receipt["result_id"].as_str().unwrap().into(),
                title: None,
            },
        )
        .await?
        .artifact;
    let mut command = message("attached");
    command.text = "only this user text".into();
    command.context_refs.push(ArtifactRef {
        artifact_id: artifact.id,
    });
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, command)
        .await?;
    f.terminal(&s.session_id, &r.turn_id).await?;
    let page = f
        .service
        .remote_sessions()
        .history(&f.principal(), &s.session_id, &PageQuery::default())
        .await?;
    let user = page.items.iter().find(|m| m.role == "user").unwrap();
    assert_eq!(user.text, "only this user text");
    Ok(())
}
