#[path = "support/zenkb_product.rs"]
mod support;
use anyhow::{ensure, Result};
use serde_json::json;
use sha2::{Digest, Sha256};
use support::*;

async fn automatic_once() -> Result<serde_json::Value> {
    let f = Case::start(0, "automatic", false, false).await?;
    let started = std::time::Instant::now();
    f.submit().await?;
    let elapsed_ms = started.elapsed().as_millis();
    let seen = f.model.0.lock().unwrap().2.clone();
    ensure!(seen.len() == 1, "automatic_model_dispatch_count");
    let text = seen[0]
        .messages
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let audit = f.automatic_event().await?;
    ensure!(
        text.contains("[Retrieved Knowledge]") && text.contains(BODY_MARKER),
        "automatic_actual_context_missing safe_audit={}",
        audit
    );
    ensure!(
        text.contains(f.info["instance_id"].as_str().unwrap()),
        "automatic_version_identity_missing"
    );
    ensure!(
        audit["rendered_bytes"].as_u64().is_some_and(|n| n <= 4096),
        "automatic_render_limit"
    );
    ensure!(
        audit["backend_diagnostics"][0]["adapter_kind"] == "zenkb_http",
        "automatic_actual_backend"
    );
    ensure!(
        audit["backend_diagnostics"][0]["backend_request_id"].is_string(),
        "automatic_request_correlation"
    );
    let checks = json!({"model_requests":seen.len(),"elapsed_ms":elapsed_ms,"guarded_context":true,"safe_audit":audit,"input_sha256":format!("{:x}",Sha256::digest(QUERY.as_bytes())),"model_messages_sha256":format!("{:x}",Sha256::digest(text.as_bytes())),"instance_id":f.info["instance_id"],"collection_id":f.info["collection_id"]});
    f.stop().await?;
    Ok(checks)
}

#[tokio::test]
#[ignore = "requires isolated real ZenKB processes"]
async fn real_automatic_retrieval_reaches_prompt() -> Result<()> {
    // Each independent service/session gets one attempt, using the explicitly
    // selected product budget. Failed turns are never retried.
    let budget = if std::env::var("ZENKB_SEARCH_BUDGET_MS").as_deref() == Ok("15000") {
        15000
    } else {
        500
    };
    let mut attempts = Vec::new();
    for _ in 0..3 {
        attempts.push(automatic_once().await?);
    }
    report(
        "real_automatic_retrieval_reaches_prompt",
        json!({"attempts":attempts,"all_fresh_sessions":true,"deadline_ms_per_turn":budget,"generation_model":"scripted"}),
    )
    .await
}

#[tokio::test]
#[ignore = "requires isolated real ZenKB processes"]
async fn real_search_fetch_reentry_preserves_reference() -> Result<()> {
    let f = Case::start(0, "disabled", false, true).await?;
    f.submit().await?;
    let seen = f.model.0.lock().unwrap().2.clone();
    ensure!(seen.len() == 3, "model_search_fetch_reentry_count");
    let search = tool_output(&seen[1], "knowledge.search")?;
    let fetch = tool_output(&seen[2], "knowledge.fetch")?;
    ensure!(
        search.to_string().len() <= 65536 && fetch.to_string().len() <= 65536,
        "final_tool_json_budget"
    );
    ensure!(
        fetch["content"].as_str().is_some_and(|s| s.len() <= 32768),
        "fetch_text_budget"
    );
    ensure!(
        search["hits"][0]["citation"]["reference"] == fetch["citation"]["reference"],
        "reference_changed_during_fetch"
    );
    ensure!(
        fetch["adapter_kind"] == "zenkb_http",
        "fetch_actual_backend"
    );
    ensure!(
        fetch["content"]
            .as_str()
            .is_some_and(|s| s.contains(BODY_MARKER)),
        "model_did_not_receive_real_body"
    );
    let usage = f.usage().await?;
    ensure!(
        (usage.searches, usage.fetched, usage.consumed, usage.cited) == (1, 1, 1, 1),
        "actual_usage_chain_incomplete"
    );
    f.assert_private_audit().await?;
    report("real_search_fetch_reentry_preserves_reference",json!({"search":1,"fetch":1,"consumed":1,"cited":1,"exact_reference":true,"actual_guard":true,"version_uri":fetch["citation"]["reference"]["uri"],"full_digest":fetch["citation"]["reference"]["content_digest"],"model_body_sha256":format!("{:x}",Sha256::digest(fetch["content"].as_str().unwrap().as_bytes())),"tool_json_bytes":fetch.to_string().len()})).await?;
    f.stop().await
}

#[tokio::test]
#[ignore = "requires isolated real ZenKB processes"]
async fn real_optional_outage_and_required_blocker() -> Result<()> {
    control("stop_api", json!({"instance":0})).await?;
    for required in [false, true] {
        let f = Case::start(0, "automatic", required, false).await?;
        let result = f.submit().await?;
        let count = f.model.0.lock().unwrap().2.len();
        ensure!(
            count == if required { 0 } else { 1 },
            "outage_required_policy_model_dispatch"
        );
        ensure!(
            !required || result.task_lifecycle_state != "COMPLETED",
            "required_outage_not_blocked"
        );
        let e = f.automatic_event().await?;
        ensure!(
            e["state"] == "degraded" && e["selected_hit_count"] == 0,
            "outage_became_zero_match_or_success"
        );
        f.stop().await?;
        let unrelated = Case::start(0, "disabled", required, false).await?;
        ensure!(
            unrelated.submit().await?.task_lifecycle_state == "COMPLETED",
            "unrelated_task_blocked"
        );
        unrelated.stop().await?;
    }
    control("start_api", json!({"instance":0})).await?;
    report("real_optional_outage_and_required_blocker",json!({"real_api_stopped":true,"optional_continues":true,"required_blocks":true,"unrelated_continues":true})).await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires isolated real ZenKB processes"]
async fn real_revoke_update_and_key_rotation() -> Result<()> {
    let f = Case::start(0, "disabled", false, false).await?;
    let value = f.search().await?;
    let old = handle(&value)?;
    let before = f.fetch(&old).await?;
    control("update_and_rotate_signing", json!({"instance":0})).await?;
    let after = f.fetch(&old).await?;
    ensure!(
        before["content"] == after["content"]
            && before["citation"]["reference"] == after["citation"]["reference"],
        "old_version_not_exact_after_rotation"
    );
    control(
        "revoke_grants",
        json!({"instance":0,"client_id":f.info["client_id"]}),
    )
    .await?;
    ensure!(
        f.fetch(&old).await.is_err(),
        "revoked_old_handle_read_succeeded"
    );
    control(
        "restore_grants",
        json!({"instance":0,"client_id":f.info["client_id"]}),
    )
    .await?;
    let rotated = control(
        "rotate_client",
        json!({"instance":0,"client_id":f.info["client_id"]}),
    )
    .await?;
    ensure!(
        f.fetch(&old).await.is_err(),
        "revoked_client_key_still_works"
    );
    f.set_secret(
        rotated["secret"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("rotation_secret_missing"))?,
    );
    ensure!(
        f.fetch(&old).await?["content"] == before["content"],
        "rotated_client_cannot_read_retained_version"
    );
    report("real_revoke_update_and_key_rotation",json!({"old_version_exact":true,"native_token_retained":true,"grant_revoke_enforced":true,"old_client_key_rejected":true,"new_key_recovers":true})).await?;
    f.stop().await
}

#[tokio::test]
#[ignore = "requires isolated real ZenKB processes"]
async fn real_remove_reconnect_replace_keeps_kb_data() -> Result<()> {
    let mut f = Case::start(0, "disabled", false, false).await?;
    let old = handle(&f.search().await?)?;
    let before = control("snapshot", json!({"instance":0})).await?;
    f.stop_service().await?;
    f.remove_configuration()?;
    f.start_service(false).await?;
    ensure!(
        f.fetch(&old).await.is_err(),
        "removed_configuration_redeems_old_handle"
    );
    ensure!(
        f.submit().await?.task_lifecycle_state == "COMPLETED",
        "removed_optional_source_blocks_task"
    );
    f.stop_service().await?;
    f.restore_configuration()?;
    f.start_service(true).await?;
    ensure!(
        f.fetch(&old).await.is_err(),
        "restart_without_binding_redeems_old_handle"
    );
    let fresh = handle(&f.search().await?)?;
    f.fetch(&fresh).await?;
    let replacement = Case::start(1, "disabled", false, false).await?;
    ensure!(
        replacement.info["instance_id"] != f.info["instance_id"],
        "replacement_identity_not_distinct"
    );
    ensure!(
        replacement.fetch(&old).await.is_err(),
        "replacement_redeems_old_handle"
    );
    replacement
        .fetch(&handle(&replacement.search().await?)?)
        .await?;
    let after = control("snapshot", json!({"instance":0})).await?;
    ensure!(before == after, "remove_reconnect_changed_kb_data");
    report("real_remove_reconnect_replace_keeps_kb_data",json!({"data_before":before,"data_after":after,"removed_reference_rejected":true,"same_instance_research":true,"replacement_isolated":true})).await?;
    replacement.stop().await?;
    f.stop().await
}

#[tokio::test]
#[ignore = "requires isolated real ZenKB processes"]
async fn real_generic_client_without_zen() -> Result<()> {
    let f = Case::start(0, "disabled", false, false).await?;
    let info = f.info.clone();
    let before = control("snapshot", json!({"instance":0})).await?;
    f.stop().await?;
    generic_flow(&info).await?;
    let after = control("snapshot", json!({"instance":0})).await?;
    ensure!(before == after, "generic_client_changed_retained_data");
    report("real_generic_client_without_zen",json!({"zen_service_stopped":true,"generic_search_resolve":true,"data_before":before,"data_after":after})).await?;
    Ok(())
}
