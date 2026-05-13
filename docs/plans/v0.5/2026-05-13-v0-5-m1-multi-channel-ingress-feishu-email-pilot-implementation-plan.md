# v0.5-M1 Multi-Channel Ingress Feishu/Email Pilot Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Build the `V0.5-M1` multi-channel ingress baseline: service-owned channel identity, thread binding, ingress/egress delivery persistence, adapter contract, channel diagnostics, and one pilot-ready Feishu/Email loopback-ready channel path.

**Architecture:** Add a new `channel` domain and store surface beside the existing gateway binding substrate, then route channel ingress through `zen-agent-service` into service-owned sessions and tasks. Channel adapters translate external payloads into normalized ingress/egress records only; they do not own runtime, approval, profile, skill, learning, stewardship, or autonomy truth.

**Tech Stack:** Rust workspace, Tokio, async-trait, sqlx SQLite, tonic/prost gRPC, existing `zen-agent-domain` / `ports` / `adapters` / `app` / `proto` / `service` / `cli` / `tui` crates.

## Boundaries

This plan implements only `V0.5-M1`.

In scope:

- `Channel`, `ChannelIdentityBinding`, `ChannelThreadBinding`, `IngressEvent`, `EgressEvent`, and `DeliveryAttempt` vocabulary
- service-owned channel store and SQLite persistence
- adapter contract for Feishu and Email payload normalization
- app-level channel ingress that binds external channel threads to service sessions
- app-level delivery outbox and delivery diagnostics
- gRPC/CLI/TUI thin-client surfaces for channel list, enable/disable/test, identity bind/reset, thread inspect, and delivery diagnostics
- regression checks proving v0.4 learning/profile/skill lifecycle behavior is not bypassed

Out of scope:

- `V0.5-M2` stewardship goals, follow-up tasks, and watch triggers
- `V0.5-M3` autonomy levels, delegation scope, revocation, and audit engine
- real Feishu/Email network clients, OAuth, webhook verification, IMAP/SMTP polling, browser, voice, ACP, MCP, plugin marketplace, or multi-tenant governance

## Task 1: Channel Domain Vocabulary

**Files:**

- Create: `crates/zen-agent-domain/src/channel.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Test: `crates/zen-agent-domain/tests/channel_domain_smoke.rs`

**Step 1: Write the failing domain smoke test**

Create `crates/zen-agent-domain/tests/channel_domain_smoke.rs`:

```rust
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    Channel, ChannelCapability, ChannelIdentityBinding, ChannelIdentityBindingState,
    ChannelId, ChannelKind, ChannelRiskClass, ChannelState, ChannelThreadBinding,
    ChannelThreadBindingState, DeliveryAttempt, DeliveryAttemptState, EgressEvent,
    EgressEventKind, IngressEvent, IngressEventKind, SessionId,
};

#[test]
fn channel_domain_validates_ingress_identity_thread_and_delivery_contract() {
    let now = OffsetDateTime::now_utc();
    let channel = Channel::new(
        ChannelId(Uuid::new_v4()),
        ChannelKind::Feishu,
        "feishu.default",
        ChannelRiskClass::TeamCollaboration,
        vec![ChannelCapability::InboundText, ChannelCapability::OutboundText],
        now,
    );

    assert_eq!(channel.state, ChannelState::Disabled);
    assert_eq!(channel.kind.as_str(), "FEISHU");
    assert!(channel.validate().is_ok());

    let identity = ChannelIdentityBinding::new(
        Uuid::new_v4(),
        channel.channel_id.clone(),
        "feishu-user-1",
        "default",
        now,
    );
    assert_eq!(identity.state, ChannelIdentityBindingState::Active);
    assert!(identity.validate().is_ok());

    let thread = ChannelThreadBinding::new(
        Uuid::new_v4(),
        channel.channel_id.clone(),
        "thread-1",
        SessionId(Uuid::new_v4()),
        "default",
        now,
    );
    assert_eq!(thread.state, ChannelThreadBindingState::Active);
    assert!(thread.validate().is_ok());

    let ingress = IngressEvent::received_text(
        Uuid::new_v4(),
        channel.channel_id.clone(),
        "msg-1",
        "thread-1",
        "feishu-user-1",
        "hello from feishu",
        now,
    );
    assert_eq!(ingress.kind, IngressEventKind::MessageReceived);
    assert!(ingress.validate().is_ok());

    let egress = EgressEvent::assistant_response(
        Uuid::new_v4(),
        channel.channel_id.clone(),
        thread.thread_binding_id.clone(),
        "reply body",
        now,
    );
    assert_eq!(egress.kind, EgressEventKind::AssistantResponse);
    assert!(egress.validate().is_ok());

    let attempt = DeliveryAttempt::queued(Uuid::new_v4(), egress.egress_event_id.clone(), now);
    assert_eq!(attempt.state, DeliveryAttemptState::Queued);
    assert!(attempt.validate().is_ok());
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-domain --test channel_domain_smoke -q`

Expected: FAIL with unresolved imports for the new channel types.

**Step 3: Implement the minimal domain module**

Create `crates/zen-agent-domain/src/channel.rs` with:

- id newtypes: `ChannelId`, `ChannelIdentityBindingId`, `ChannelThreadBindingId`, `IngressEventId`, `EgressEventId`, `DeliveryAttemptId`
- enums with `as_str()` methods: `ChannelKind`, `ChannelState`, `ChannelCapability`, `ChannelRiskClass`, `ChannelIdentityBindingState`, `ChannelThreadBindingState`, `IngressEventKind`, `EgressEventKind`, `DeliveryAttemptState`
- records: `Channel`, `ChannelIdentityBinding`, `ChannelThreadBinding`, `IngressEvent`, `EgressEvent`, `DeliveryAttempt`
- constructors used by the test
- `validate()` methods enforcing non-empty adapter ids, external ids, message text, and workspace ids

Use `serde::{Serialize, Deserialize}`, `time::OffsetDateTime`, `uuid::Uuid`, and existing `SessionId`.

Modify `crates/zen-agent-domain/src/lib.rs`:

```rust
mod channel;
pub use channel::{
    Channel, ChannelCapability, ChannelId, ChannelIdentityBinding,
    ChannelIdentityBindingId, ChannelIdentityBindingState, ChannelKind, ChannelRiskClass,
    ChannelState, ChannelThreadBinding, ChannelThreadBindingId, ChannelThreadBindingState,
    DeliveryAttempt, DeliveryAttemptId, DeliveryAttemptState, EgressEvent, EgressEventId,
    EgressEventKind, IngressEvent, IngressEventId, IngressEventKind,
};
```

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-domain --test channel_domain_smoke -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-domain/src/channel.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/channel_domain_smoke.rs
git commit -m "feat: add channel domain vocabulary"
```

## Task 2: Channel Store And Adapter Ports

**Files:**

- Create: `crates/zen-agent-ports/src/channel_store.rs`
- Create: `crates/zen-agent-ports/src/channel_adapter.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Test: `crates/zen-agent-ports/tests/channel_ports_smoke.rs`

**Step 1: Write the failing port smoke test**

Create `crates/zen-agent-ports/tests/channel_ports_smoke.rs`:

```rust
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    Channel, ChannelCapability, ChannelId, ChannelKind, ChannelRiskClass, DeliveryAttempt,
    EgressEvent, IngressEvent,
};
use zen_agent_ports::{
    ChannelAdapterPort, ChannelAdapterTestResult, ChannelStorePort,
    NormalizedChannelInbound, OutboundChannelMessage,
};

#[tokio::test]
async fn channel_ports_define_store_and_adapter_contracts() -> anyhow::Result<()> {
    #[derive(Clone, Default)]
    struct NoopAdapter;

    #[async_trait]
    impl ChannelAdapterPort for NoopAdapter {
        async fn normalize_inbound(&self, raw_payload_json: String) -> anyhow::Result<NormalizedChannelInbound> {
            Ok(NormalizedChannelInbound {
                external_message_id: "msg-1".to_owned(),
                external_thread_id: "thread-1".to_owned(),
                external_user_id: "user-1".to_owned(),
                text: raw_payload_json,
                attachments_json: "[]".to_owned(),
            })
        }

        async fn render_outbound(&self, event: &EgressEvent) -> anyhow::Result<OutboundChannelMessage> {
            Ok(OutboundChannelMessage {
                external_thread_id: "thread-1".to_owned(),
                body_text: event.body_text.clone(),
                payload_json: "{}".to_owned(),
            })
        }

        async fn test_channel(&self) -> anyhow::Result<ChannelAdapterTestResult> {
            Ok(ChannelAdapterTestResult {
                adapter_id: "noop".to_owned(),
                status: "READY".to_owned(),
                details: "ok".to_owned(),
            })
        }
    }

    let adapter = NoopAdapter;
    let inbound = adapter.normalize_inbound("hello".to_owned()).await?;
    assert_eq!(inbound.external_thread_id, "thread-1");
    assert_eq!(adapter.test_channel().await?.status, "READY");

    fn assert_store_port<T: ChannelStorePort>() {}
    struct PlaceholderStore;
    #[async_trait]
    impl ChannelStorePort for PlaceholderStore {
        async fn upsert_channel(&self, channel: Channel) -> anyhow::Result<Channel> { Ok(channel) }
        async fn get_channel(&self, _channel_id: &ChannelId) -> anyhow::Result<Option<Channel>> { Ok(None) }
        async fn get_channel_by_adapter_id(&self, _adapter_id: &str) -> anyhow::Result<Option<Channel>> { Ok(None) }
        async fn list_channels(&self) -> anyhow::Result<Vec<Channel>> { Ok(vec![]) }
        async fn set_channel_enabled(&self, _channel_id: &ChannelId, _enabled: bool) -> anyhow::Result<Option<Channel>> { Ok(None) }
        async fn upsert_identity_binding(&self, binding: zen_agent_domain::ChannelIdentityBinding) -> anyhow::Result<zen_agent_domain::ChannelIdentityBinding> { Ok(binding) }
        async fn reset_identity_binding(&self, _binding_id: &zen_agent_domain::ChannelIdentityBindingId) -> anyhow::Result<Option<zen_agent_domain::ChannelIdentityBinding>> { Ok(None) }
        async fn get_identity_binding(&self, _channel_id: &ChannelId, _external_user_id: &str) -> anyhow::Result<Option<zen_agent_domain::ChannelIdentityBinding>> { Ok(None) }
        async fn upsert_thread_binding(&self, binding: zen_agent_domain::ChannelThreadBinding) -> anyhow::Result<zen_agent_domain::ChannelThreadBinding> { Ok(binding) }
        async fn get_thread_binding(&self, _channel_id: &ChannelId, _external_thread_id: &str) -> anyhow::Result<Option<zen_agent_domain::ChannelThreadBinding>> { Ok(None) }
        async fn list_thread_bindings(&self, _channel_id: Option<&ChannelId>) -> anyhow::Result<Vec<zen_agent_domain::ChannelThreadBinding>> { Ok(vec![]) }
        async fn record_ingress_event(&self, event: IngressEvent) -> anyhow::Result<IngressEvent> { Ok(event) }
        async fn get_ingress_event_by_external_message_id(&self, _channel_id: &ChannelId, _external_message_id: &str) -> anyhow::Result<Option<IngressEvent>> { Ok(None) }
        async fn record_egress_event(&self, event: EgressEvent) -> anyhow::Result<EgressEvent> { Ok(event) }
        async fn enqueue_delivery_attempt(&self, attempt: DeliveryAttempt) -> anyhow::Result<DeliveryAttempt> { Ok(attempt) }
        async fn list_delivery_attempts(&self, _limit: usize) -> anyhow::Result<Vec<DeliveryAttempt>> { Ok(vec![]) }
    }
    assert_store_port::<PlaceholderStore>();

    let channel = Channel::new(
        ChannelId(Uuid::new_v4()),
        ChannelKind::Email,
        "email.default",
        ChannelRiskClass::AsyncPersonal,
        vec![ChannelCapability::InboundText],
        OffsetDateTime::now_utc(),
    );
    assert_eq!(channel.kind.as_str(), "EMAIL");
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-ports --test channel_ports_smoke -q`

Expected: FAIL with unresolved port traits and DTOs.

**Step 3: Implement ports**

Create `crates/zen-agent-ports/src/channel_store.rs` with an `async_trait` trait matching the methods in the test.

Create `crates/zen-agent-ports/src/channel_adapter.rs` with:

```rust
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::EgressEvent;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedChannelInbound {
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    pub text: String,
    pub attachments_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundChannelMessage {
    pub external_thread_id: String,
    pub body_text: String,
    pub payload_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelAdapterTestResult {
    pub adapter_id: String,
    pub status: String,
    pub details: String,
}

#[async_trait]
pub trait ChannelAdapterPort: Send + Sync {
    async fn normalize_inbound(&self, raw_payload_json: String) -> Result<NormalizedChannelInbound>;
    async fn render_outbound(&self, event: &EgressEvent) -> Result<OutboundChannelMessage>;
    async fn test_channel(&self) -> Result<ChannelAdapterTestResult>;
}
```

Modify `crates/zen-agent-ports/src/lib.rs` to export both modules and traits.

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-ports --test channel_ports_smoke -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-ports/src/channel_store.rs crates/zen-agent-ports/src/channel_adapter.rs crates/zen-agent-ports/src/lib.rs crates/zen-agent-ports/tests/channel_ports_smoke.rs
git commit -m "feat: add channel store and adapter ports"
```

## Task 3: SQLite Channel Persistence

**Files:**

- Create: `crates/zen-agent-adapters/src/sqlite/channel_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/mod.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Test: `crates/zen-agent-adapters/tests/sqlite_channel_store_smoke.rs`

**Step 1: Write the failing SQLite smoke test**

Create `crates/zen-agent-adapters/tests/sqlite_channel_store_smoke.rs`:

```rust
use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    Channel, ChannelCapability, ChannelId, ChannelIdentityBinding, ChannelKind,
    ChannelRiskClass, ChannelState, ChannelThreadBinding, DeliveryAttempt, DeliveryAttemptState,
    EgressEvent, IngressEvent, SessionId, SessionLifecycleState, SessionRecord,
};
use zen_agent_ports::{ChannelStorePort, SessionStorePort};

#[tokio::test]
async fn sqlite_channel_store_persists_channel_bindings_events_and_delivery_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-store");
    let now = OffsetDateTime::now_utc();

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = first
        .create_session(SessionRecord {
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "default".to_owned(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;

    let channel = first
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Feishu,
            "feishu.default",
            ChannelRiskClass::TeamCollaboration,
            vec![ChannelCapability::InboundText, ChannelCapability::OutboundText],
            now,
        ))
        .await?;
    let enabled = first
        .set_channel_enabled(&channel.channel_id, true)
        .await?
        .expect("channel should exist");
    assert_eq!(enabled.state, ChannelState::Enabled);

    let identity = first
        .upsert_identity_binding(ChannelIdentityBinding::new(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "feishu-user-1",
            "default",
            now,
        ))
        .await?;
    assert_eq!(identity.external_user_id, "feishu-user-1");

    let thread = first
        .upsert_thread_binding(ChannelThreadBinding::new(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "thread-1",
            session.session_id.clone(),
            "default",
            now,
        ))
        .await?;

    let ingress = first
        .record_ingress_event(IngressEvent::received_text(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "msg-1",
            "thread-1",
            "feishu-user-1",
            "hello",
            now,
        ))
        .await?;
    assert_eq!(ingress.external_message_id, "msg-1");

    let egress = first
        .record_egress_event(EgressEvent::assistant_response(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            thread.thread_binding_id.clone(),
            "reply",
            now,
        ))
        .await?;
    first
        .enqueue_delivery_attempt(DeliveryAttempt::queued(
            Uuid::new_v4(),
            egress.egress_event_id.clone(),
            now,
        ))
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert!(reopened.get_channel_by_adapter_id("feishu.default").await?.is_some());
    assert!(reopened
        .get_identity_binding(&channel.channel_id, "feishu-user-1")
        .await?
        .is_some());
    assert_eq!(
        reopened
            .get_thread_binding(&channel.channel_id, "thread-1")
            .await?
            .expect("thread binding")
            .session_id,
        session.session_id
    );
    assert!(reopened
        .get_ingress_event_by_external_message_id(&channel.channel_id, "msg-1")
        .await?
        .is_some());
    assert_eq!(
        reopened.list_delivery_attempts(10).await?[0].state,
        DeliveryAttemptState::Queued
    );
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-adapters --test sqlite_channel_store_smoke -q`

Expected: FAIL because SQLite schema and `ChannelStorePort` implementation do not exist.

**Step 3: Add schema and store implementation**

Modify `crates/zen-agent-adapters/src/sqlite/schema.rs` to create:

- `channels` with unique `adapter_id`
- `channel_identity_bindings` unique on `(channel_id, external_user_id)`
- `channel_thread_bindings` unique on `(channel_id, external_thread_id)`
- `channel_ingress_events` unique on `(channel_id, external_message_id)`
- `channel_egress_events`
- `channel_delivery_attempts`

Use text enum checks matching domain `as_str()` values. Add indexes for adapter id, identity lookup, thread lookup, ingress idempotency, and delivery state.

Create `crates/zen-agent-adapters/src/sqlite/channel_store.rs` implementing `ChannelStorePort` for `SqliteRuntimeStateStore`. Follow existing `gateway_binding_store.rs`, `profile_store.rs`, and `skill_registry_store.rs` patterns:

- serialize capability vectors as JSON strings
- reuse `format_timestamp` and `parse_timestamp` from `session_store`
- parse ids with `Uuid::parse_str`
- on upsert, update mutable state and `updated_at`, but do not silently change external ids

Modify `crates/zen-agent-adapters/src/sqlite/mod.rs`:

```rust
mod channel_store;
```

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-adapters --test sqlite_channel_store_smoke -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-adapters/src/sqlite/schema.rs crates/zen-agent-adapters/src/sqlite/channel_store.rs crates/zen-agent-adapters/src/sqlite/mod.rs crates/zen-agent-adapters/tests/sqlite_channel_store_smoke.rs
git commit -m "feat: persist channel ingress state"
```

## Task 4: Feishu And Email Adapter Contract Baseline

**Files:**

- Create: `crates/zen-agent-adapters/src/channels/mod.rs`
- Create: `crates/zen-agent-adapters/src/channels/feishu.rs`
- Create: `crates/zen-agent-adapters/src/channels/email.rs`
- Modify: `crates/zen-agent-adapters/src/lib.rs`
- Test: `crates/zen-agent-adapters/tests/channel_adapter_smoke.rs`

**Step 1: Write the failing adapter smoke test**

Create `crates/zen-agent-adapters/tests/channel_adapter_smoke.rs`:

```rust
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{EmailChannelAdapter, FeishuChannelAdapter};
use zen_agent_domain::{
    ChannelId, ChannelThreadBinding, EgressEvent, SessionId,
};
use zen_agent_ports::ChannelAdapterPort;

#[tokio::test]
async fn feishu_adapter_normalizes_inbound_and_renders_outbound_without_network() -> anyhow::Result<()> {
    let adapter = FeishuChannelAdapter::new("feishu.default");
    let inbound = adapter
        .normalize_inbound(r#"{"message_id":"m1","chat_id":"c1","sender_id":"u1","text":"hello"}"#.to_owned())
        .await?;
    assert_eq!(inbound.external_message_id, "m1");
    assert_eq!(inbound.external_thread_id, "c1");
    assert_eq!(inbound.external_user_id, "u1");
    assert_eq!(inbound.text, "hello");

    let now = OffsetDateTime::now_utc();
    let thread = ChannelThreadBinding::new(
        Uuid::new_v4(),
        ChannelId(Uuid::new_v4()),
        "c1",
        SessionId(Uuid::new_v4()),
        "default",
        now,
    );
    let egress = EgressEvent::assistant_response(
        Uuid::new_v4(),
        thread.channel_id.clone(),
        thread.thread_binding_id.clone(),
        "reply",
        now,
    );
    let outbound = adapter.render_outbound(&egress).await?;
    assert_eq!(outbound.body_text, "reply");
    assert_eq!(adapter.test_channel().await?.status, "CONTRACT_READY");
    Ok(())
}

#[tokio::test]
async fn email_adapter_normalizes_inbound_and_renders_outbound_without_network() -> anyhow::Result<()> {
    let adapter = EmailChannelAdapter::new("email.default");
    let inbound = adapter
        .normalize_inbound(r#"{"message_id":"mail-1","thread_id":"subject:demo","from":"user@example.com","text":"hello email"}"#.to_owned())
        .await?;
    assert_eq!(inbound.external_message_id, "mail-1");
    assert_eq!(inbound.external_thread_id, "subject:demo");
    assert_eq!(inbound.external_user_id, "user@example.com");
    assert_eq!(inbound.text, "hello email");
    assert_eq!(adapter.test_channel().await?.status, "CONTRACT_READY");
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-adapters --test channel_adapter_smoke -q`

Expected: FAIL with missing adapters.

**Step 3: Implement deterministic no-network adapters**

Create `crates/zen-agent-adapters/src/channels/feishu.rs` and `email.rs` implementing `ChannelAdapterPort`.

Rules:

- accept only JSON payloads for M1
- Feishu expected keys: `message_id`, `chat_id`, `sender_id`, `text`
- Email expected keys: `message_id`, `thread_id`, `from`, `text`
- `attachments_json` is `"[]"` for M1
- `test_channel()` returns `CONTRACT_READY`, not `NETWORK_READY`
- `render_outbound()` returns a normalized `OutboundChannelMessage`; it must not send network traffic

Modify `crates/zen-agent-adapters/src/channels/mod.rs`:

```rust
mod email;
mod feishu;

pub use email::EmailChannelAdapter;
pub use feishu::FeishuChannelAdapter;
```

Modify `crates/zen-agent-adapters/src/lib.rs` to export both adapters.

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-adapters --test channel_adapter_smoke -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-adapters/src/channels crates/zen-agent-adapters/src/lib.rs crates/zen-agent-adapters/tests/channel_adapter_smoke.rs
git commit -m "feat: add feishu and email channel adapter contracts"
```

## Task 5: App-Level Channel Ingress Service

**Files:**

- Create: `crates/zen-agent-app/src/channel_ingress.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Test: `crates/zen-agent-app/tests/channel_ingress_smoke.rs`

**Step 1: Write the failing app smoke test**

Create `crates/zen-agent-app/tests/channel_ingress_smoke.rs`:

```rust
use zen_agent_app::{
    build_sqlite_backed_app_service, ChannelIngressRequest,
};

#[tokio::test]
async fn channel_ingress_creates_session_then_reuses_thread_binding_idempotently() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    service.ensure_builtin_channel_seeds().await?;
    service.enable_channel_by_adapter_id("feishu.default").await?;

    let first = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "m1".to_owned(),
            external_thread_id: "thread-1".to_owned(),
            external_user_id: "user-1".to_owned(),
            text: "hello from feishu".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        })
        .await?;
    let second = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "m2".to_owned(),
            external_thread_id: "thread-1".to_owned(),
            external_user_id: "user-1".to_owned(),
            text: "second message".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        })
        .await?;
    let duplicate = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "m2".to_owned(),
            external_thread_id: "thread-1".to_owned(),
            external_user_id: "user-1".to_owned(),
            text: "second message duplicated".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        })
        .await?;

    assert!(first.created_session);
    assert!(!second.created_session);
    assert!(!duplicate.created_session);
    assert!(duplicate.duplicate_ingress);
    assert_eq!(first.session_id, second.session_id);
    assert_eq!(second.task_id, duplicate.task_id);

    let diagnostics = service.inspect_session_diagnostics(&first.session_id).await?;
    assert_eq!(diagnostics.latest_channel_adapter_id.as_deref(), Some("feishu.default"));
    assert_eq!(diagnostics.latest_channel_thread_id.as_deref(), Some("thread-1"));
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-app --test channel_ingress_smoke -q`

Expected: FAIL with missing channel ingress API and diagnostics fields.

**Step 3: Implement app ingress**

Create `crates/zen-agent-app/src/channel_ingress.rs` with:

- `ChannelIngressRequest`
- `ChannelIngressResult`
- helpers to ensure builtin channel seeds for `feishu.default` and `email.default`
- helper to enable/disable channel by adapter id
- helper to list/inspect thread bindings

Implement methods on `SessionRuntimeAppService` in `session_runtime.rs`:

- `ensure_builtin_channel_seeds()`
- `enable_channel_by_adapter_id(adapter_id: &str)`
- `disable_channel_by_adapter_id(adapter_id: &str)`
- `submit_channel_ingress(request: ChannelIngressRequest)`

Behavior:

1. Find channel by `adapter_id`; if absent, return a clear operator error.
2. Refuse ingress for disabled channel.
3. Upsert identity binding for `(channel_id, external_user_id)`.
4. If an ingress event already exists for `(channel_id, external_message_id)`, return the previously linked session/task where possible and mark `duplicate_ingress = true`.
5. Find or create thread binding for `(channel_id, external_thread_id)`.
6. Submit the normalized text through the existing service-owned prompt/task path, not a new runtime owner.
7. Record ingress evidence and diagnostics fields.

Add `latest_channel_adapter_id`, `latest_channel_thread_id`, and `latest_channel_delivery_state` to `SessionDiagnosticsSnapshot`. Keep fields optional so existing diagnostics tests remain stable.

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-app --test channel_ingress_smoke -q`

Expected: PASS.

**Step 5: Run v0.4 regression tests**

Run:

- `cargo test -p zen-agent-app --test learning_projection_smoke -q`
- `cargo test -p zen-agent-app --test skill_lifecycle_smoke -q`

Expected: PASS. This proves channel ingress did not bypass terminal learning projection or active skill version evidence.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src/channel_ingress.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/channel_ingress_smoke.rs
git commit -m "feat: route channel ingress through service runtime"
```

## Task 6: App-Level Channel Delivery Diagnostics

**Files:**

- Create: `crates/zen-agent-app/src/channel_delivery.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Test: `crates/zen-agent-app/tests/channel_delivery_smoke.rs`

**Step 1: Write the failing delivery smoke test**

Create `crates/zen-agent-app/tests/channel_delivery_smoke.rs`:

```rust
use zen_agent_app::{build_sqlite_backed_app_service, ChannelIngressRequest};

#[tokio::test]
async fn channel_delivery_outbox_records_queued_attempt_without_changing_task_truth() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    service.ensure_builtin_channel_seeds().await?;
    service.enable_channel_by_adapter_id("email.default").await?;

    let result = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "mail-1".to_owned(),
            external_thread_id: "subject:demo".to_owned(),
            external_user_id: "user@example.com".to_owned(),
            text: "please draft a reply".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        })
        .await?;

    let queued = service
        .queue_channel_assistant_response(
            &result.session_id,
            "draft response body".to_owned(),
        )
        .await?;
    assert_eq!(queued.delivery_state, "QUEUED");

    let attempts = service.list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "QUEUED");

    let task = service.get_task(&result.task_id).await?.expect("task should still exist");
    assert_eq!(task.lifecycle_state, result.task_lifecycle_state);
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-app --test channel_delivery_smoke -q`

Expected: FAIL with missing delivery API.

**Step 3: Implement delivery outbox helpers**

Create `crates/zen-agent-app/src/channel_delivery.rs` with snapshots:

- `ChannelDeliveryAttemptSnapshot`
- `QueuedChannelDeliverySnapshot`

Add methods on `SessionRuntimeAppService`:

- `queue_channel_assistant_response(session_id: &str, body_text: String)`
- `list_channel_delivery_attempts(limit: usize)`

Behavior:

- Look up latest active thread binding for the session.
- Record `EgressEvent::assistant_response`.
- Enqueue `DeliveryAttempt::queued`.
- Do not execute network sends in M1.
- Do not alter task lifecycle state.

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-app --test channel_delivery_smoke -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/channel_delivery.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/channel_delivery_smoke.rs
git commit -m "feat: add channel delivery outbox diagnostics"
```

## Task 7: gRPC Channel Control Surface

**Files:**

- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/build.rs` if required by generated service registration
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Test: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: Write the failing gRPC smoke test**

Append to `bins/zen-agent-service/tests/grpc_smoke.rs`:

```rust
#[tokio::test]
async fn grpc_channel_control_lists_binds_and_tests_channels() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = zen_agent_proto::control::channel_control_client::ChannelControlClient::connect(endpoint.clone()).await?;

    let list = client
        .list_channels(zen_agent_proto::control::ListChannelsRequest {})
        .await?
        .into_inner();
    assert!(list.channels.iter().any(|channel| channel.adapter_id == "feishu.default"));

    let enabled = client
        .set_channel_enabled(zen_agent_proto::control::SetChannelEnabledRequest {
            adapter_id: "feishu.default".to_owned(),
            enabled: true,
        })
        .await?
        .into_inner();
    assert_eq!(enabled.channel.unwrap().state, "ENABLED");

    let test = client
        .test_channel(zen_agent_proto::control::TestChannelRequest {
            adapter_id: "feishu.default".to_owned(),
        })
        .await?
        .into_inner();
    assert_eq!(test.status, "CONTRACT_READY");

    let submit = client
        .submit_channel_ingress(zen_agent_proto::control::SubmitChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "m1".to_owned(),
            external_thread_id: "thread-1".to_owned(),
            external_user_id: "user-1".to_owned(),
            text: "hello via grpc channel".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        })
        .await?
        .into_inner();
    assert!(submit.created_session);
    assert!(!submit.session_id.is_empty());

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-service --test grpc_smoke grpc_channel_control_lists_binds_and_tests_channels -q`

Expected: FAIL because proto messages and service are missing.

**Step 3: Extend proto and service implementation**

Add proto messages:

- `ChannelSnapshot`
- `ChannelIdentityBindingSnapshot`
- `ChannelThreadBindingSnapshot`
- `DeliveryAttemptSnapshot`
- `ListChannelsRequest/Reply`
- `SetChannelEnabledRequest/Reply`
- `TestChannelRequest/Reply`
- `SubmitChannelIngressRequest/Reply`
- `ListChannelThreadBindingsRequest/Reply`
- `ListChannelDeliveryAttemptsRequest/Reply`

Add service:

```proto
service ChannelControl {
  rpc ListChannels(ListChannelsRequest) returns (ListChannelsReply);
  rpc SetChannelEnabled(SetChannelEnabledRequest) returns (SetChannelEnabledReply);
  rpc TestChannel(TestChannelRequest) returns (TestChannelReply);
  rpc SubmitChannelIngress(SubmitChannelIngressRequest) returns (SubmitChannelIngressReply);
  rpc ListChannelThreadBindings(ListChannelThreadBindingsRequest) returns (ListChannelThreadBindingsReply);
  rpc ListChannelDeliveryAttempts(ListChannelDeliveryAttemptsRequest) returns (ListChannelDeliveryAttemptsReply);
}
```

Update `bins/zen-agent-service/src/grpc.rs`:

- register `ChannelControlServer`
- map app snapshots to proto snapshots
- call `ensure_builtin_channel_seeds()` during test service startup or before `ListChannels`
- use Feishu/Email no-network adapter test status for `TestChannel`
- add channel RPC names to `GetSessionShellReply.supported_rpcs`

**Step 4: Run proto and gRPC tests**

Run:

- `cargo test -p zen-agent-proto --test proto_smoke -q`
- `cargo test -p zen-agent-service --test grpc_smoke grpc_channel_control_lists_binds_and_tests_channels -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-proto/proto/zen_agent/control_plane.proto bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "feat: expose channel control grpc surface"
```

## Task 8: CLI Thin-Client Channel Commands

**Files:**

- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/src/main.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write failing CLI formatting and command smoke tests**

Add tests to `bins/zen-agent-cli/tests/cli_smoke.rs`:

```rust
#[test]
fn cli_formats_channel_list_and_delivery_attempts() {
    let channels = vec![zen_agent_cli::client::ChannelSnapshot {
        adapter_id: "feishu.default".to_owned(),
        kind: "FEISHU".to_owned(),
        state: "ENABLED".to_owned(),
        risk_class: "TEAM_COLLABORATION".to_owned(),
        capabilities: vec!["INBOUND_TEXT".to_owned(), "OUTBOUND_TEXT".to_owned()],
    }];
    let output = zen_agent_cli::format_channels(&channels);
    assert!(output.contains("feishu.default"));
    assert!(output.contains("ENABLED"));

    let attempts = vec![zen_agent_cli::client::ChannelDeliveryAttemptSnapshot {
        delivery_attempt_id: "attempt-1".to_owned(),
        egress_event_id: "egress-1".to_owned(),
        state: "QUEUED".to_owned(),
        details: "".to_owned(),
    }];
    assert!(zen_agent_cli::format_channel_delivery_attempts(&attempts).contains("QUEUED"));
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-cli --test cli_smoke -q`

Expected: FAIL with missing CLI snapshots and formatters.

**Step 3: Implement CLI client and commands**

In `bins/zen-agent-cli/src/client.rs` add channel snapshots and methods:

- `list_channels()`
- `set_channel_enabled(adapter_id, enabled)`
- `test_channel(adapter_id)`
- `submit_channel_ingress(...)`
- `list_channel_thread_bindings(adapter_id)`
- `list_channel_delivery_attempts(limit)`

In `bins/zen-agent-cli/src/lib.rs` add formatters:

- `format_channels`
- `format_channel_thread_bindings`
- `format_channel_delivery_attempts`
- `format_channel_test_result`

In `bins/zen-agent-cli/src/main.rs` add subcommands:

- `channel list`
- `channel enable <adapter-id>`
- `channel disable <adapter-id>`
- `channel test <adapter-id>`
- `channel submit <adapter-id> <external-message-id> <external-thread-id> <external-user-id> <text>`
- `channel threads [adapter-id]`
- `channel delivery [limit]`

Keep commands thin: no direct SQLite reads and no local channel state mutation.

**Step 4: Run CLI tests**

Run: `cargo test -p zen-agent-cli --test cli_smoke -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: add cli channel controls"
```

## Task 9: TUI Thin-Client Channel Views

**Files:**

- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing TUI smoke test**

Add to `bins/zen-agent-tui/tests/tui_smoke.rs`:

```rust
#[test]
fn tui_renders_channel_status_panel() {
    let channels = vec![zen_agent_tui::client::ChannelSnapshot {
        adapter_id: "email.default".to_owned(),
        kind: "EMAIL".to_owned(),
        state: "DISABLED".to_owned(),
        risk_class: "ASYNC_PERSONAL".to_owned(),
        capabilities: vec!["INBOUND_TEXT".to_owned()],
    }];
    let rendered = zen_agent_tui::ui::render_channel_status_for_test(&channels);
    assert!(rendered.contains("email.default"));
    assert!(rendered.contains("DISABLED"));
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-tui --test tui_smoke -q`

Expected: FAIL with missing snapshots/render helper.

**Step 3: Implement TUI client snapshots and render helper**

In `bins/zen-agent-tui/src/client.rs` mirror the CLI `ChannelSnapshot`, `ChannelThreadBindingSnapshot`, and `ChannelDeliveryAttemptSnapshot`, plus read-only gRPC methods.

In `bins/zen-agent-tui/src/ui.rs` add a read-only channel status panel using existing TUI style. M1 does not need interactive enable/disable; it only needs to show channel state and diagnostics.

**Step 4: Run TUI tests**

Run: `cargo test -p zen-agent-tui --test tui_smoke -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-tui/src/client.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: show channel diagnostics in tui"
```

## Task 10: Milestone Regression And Documentation Sync

**Files:**

- Modify: `docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md`
- Modify: `docs/operations/2026-05-13-zen-agent-v0.5-known-limitations.md` if it exists; otherwise create it only if release docs already have a v0.5 operations pattern
- Test: existing focused smoke tests

**Step 1: Update milestone status**

In `docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md`, update `V0.5-M1` implementation status from `未开始` to a concise landed summary after all previous tasks pass.

Do not mark `V0.5-M2`, `V0.5-M3`, or `V0.5-M4` as started.

**Step 2: Run focused M1 acceptance tests**

Run:

- `cargo test -p zen-agent-domain --test channel_domain_smoke -q`
- `cargo test -p zen-agent-ports --test channel_ports_smoke -q`
- `cargo test -p zen-agent-adapters --test sqlite_channel_store_smoke -q`
- `cargo test -p zen-agent-adapters --test channel_adapter_smoke -q`
- `cargo test -p zen-agent-app --test channel_ingress_smoke -q`
- `cargo test -p zen-agent-app --test channel_delivery_smoke -q`
- `cargo test -p zen-agent-proto --test proto_smoke -q`
- `cargo test -p zen-agent-service --test grpc_smoke grpc_channel_control_lists_binds_and_tests_channels -q`
- `cargo test -p zen-agent-cli --test cli_smoke -q`
- `cargo test -p zen-agent-tui --test tui_smoke -q`

Expected: PASS.

**Step 3: Run v0.4 non-regression tests**

Run:

- `cargo test -p zen-agent-app --test learning_projection_smoke -q`
- `cargo test -p zen-agent-app --test profile_projection_smoke -q`
- `cargo test -p zen-agent-app --test skill_lifecycle_smoke -q`
- `cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q`
- `cargo test -p zen-agent-app --test resume_interrupt_smoke -q`

Expected: PASS.

**Step 4: Run full workspace smoke if focused tests pass**

Run: `cargo test -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md docs/operations/2026-05-13-zen-agent-v0.5-known-limitations.md
git commit -m "docs: mark v0.5 m1 channel ingress baseline"
```

Skip the operations file in `git add` if it was not created.

## Final Acceptance Criteria

- `ChannelControl` gRPC surface can list built-in `feishu.default` and `email.default` channels.
- Operator can enable/disable/test a channel through gRPC and CLI.
- Channel ingress creates or reuses service-owned sessions via channel/thread identity binding.
- Duplicate inbound messages are idempotent by `(channel_id, external_message_id)`.
- Delivery outbox records queued outbound attempts without sending network traffic.
- Feishu and Email adapters are contract-ready and no-network.
- CLI/TUI remain thin clients and do not read SQLite directly.
- v0.4 learning/profile/skill lifecycle tests still pass.
- No stewardship, autonomy, browser, voice, ACP, MCP, plugin marketplace, or multi-tenant governance code is introduced in M1.
