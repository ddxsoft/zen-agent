### Task 6: Run Focused M1-M4 Carry-Forward Gates

**Files:**
- Modify: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md`
- Modify: `docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md`

**Interfaces:**
- Consumes: M1-M4 tests and evidence.
- Produces: recorded focused validation evidence.

- [ ] **Step 1: List focused test targets**

```powershell
cargo test -p zen-agent-channeld --test channeld_config_smoke -- --list
cargo test -p zen-agent-channeld --test channeld_client_smoke -- --list
cargo test -p zen-agent-channeld --test channeld_registry_smoke -- --list
cargo test -p zen-agent-channeld --test channeld_feishu_webhook_smoke -- --list
cargo test -p zen-agent-channeld --test channeld_email_poll_smoke -- --list
cargo test -p zen-agent-channeld --test channeld_supervision_smoke -- --list
cargo test -p zen-agent-ports --test channel_transport_registry_ports_smoke -- --list
cargo test -p zen-agent-app --test channel_delivery_smoke -- --list
cargo test -p zen-agent-service --test grpc_smoke -- --list
```

Expected: each target lists tests; none report `0 tests`.

- [ ] **Step 2: Run M1-M2 gates**

```powershell
cargo test -p zen-agent-channeld --test channeld_config_smoke defaults_disable_all_listeners_and_pollers -q
cargo test -p zen-agent-channeld --test channeld_config_smoke invalid_endpoint_or_backoff_is_rejected -q
cargo test -p zen-agent-channeld --test channeld_config_smoke health_snapshot_is_local_and_redaction_safe -q
cargo test -p zen-agent-service --test grpc_smoke channeld_feishu_callback_bridge_uses_service_owned_verification -q
cargo test -p zen-agent-service --test grpc_smoke channeld_feishu_callback_bridge_matches_http_challenge_semantics -q
cargo test -p zen-agent-service --test grpc_smoke channeld_email_ingress_bridge_submits_channel_ingress -q
cargo test -p zen-agent-channeld --test channeld_client_smoke service_unavailable_is_redacted_and_retryable -q
```

Expected: pass.

- [ ] **Step 3: Run M3 gates**

```powershell
cargo test -p zen-agent-ports --test channel_transport_registry_ports_smoke registry_contract_exposes_adapter_transport_and_check_slots -q
cargo test -p zen-agent-app --test channel_delivery_smoke registry_resolves_feishu_delivery_transport -q
cargo test -p zen-agent-app --test channel_delivery_smoke registry_resolves_email_fixture_transport -q
cargo test -p zen-agent-service --test grpc_smoke feishu_transport_check_uses_registry_transport -q
cargo test -p zen-agent-channeld --test channeld_registry_smoke channeld_resolves_email_inbound_via_shared_registry -q
cargo test -p zen-agent-channeld --test channeld_registry_smoke channeld_does_not_construct_adapters_directly -q
```

Expected: pass.

- [ ] **Step 4: Run M4 gates**

```powershell
cargo test -p zen-agent-channeld --test channeld_feishu_webhook_smoke forwards_feishu_callback_envelope_to_service -q
cargo test -p zen-agent-channeld --test channeld_feishu_webhook_smoke returns_unavailable_when_service_bridge_fails -q
cargo test -p zen-agent-channeld --test channeld_email_poll_smoke email_poll_advances_checkpoint_after_batch_accept -q
cargo test -p zen-agent-channeld --test channeld_email_poll_smoke email_poll_does_not_advance_checkpoint_when_service_unavailable -q
cargo test -p zen-agent-channeld --test channeld_email_poll_smoke email_poll_does_not_advance_checkpoint_on_partial_batch_failure -q
cargo test -p zen-agent-channeld --test channeld_email_poll_smoke email_poll_resumes_from_checkpoint_file_when_configured -q
cargo test -p zen-agent-channeld --test channeld_supervision_smoke reconnect_backoff_and_shutdown_are_bounded -q
```

Expected: pass.

- [ ] **Step 5: Run M5 focused gates**

```powershell
cargo test -p zen-agent-channeld --test channeld_config_smoke shared_dual_ingress_configuration_is_rejected_or_warned -q
cargo test -p zen-agent-service --test channeld_closed_loop_smoke feishu_channeld_path_closes_loop_under_explicit_config -q
cargo test -p zen-agent-service --test release_closure_smoke v0_11_1 -q
```

Expected: pass.

- [ ] **Step 6: Record evidence**

Update evidence and validation notes with command status, elapsed time if available, and warnings. If any command fails for a real regression, stop and fix the regression before continuing. If a command is environment-blocked, record exact command, timestamp, error, and why it is accepted or not accepted.

- [ ] **Step 7: Commit**

```powershell
git add docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md
git commit -m "docs: record v0.11.1 focused release gates"
```

---

