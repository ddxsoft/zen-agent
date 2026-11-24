# v0.25.0 Team Feishu-Independent Pairing Code Auth Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Target Version:** `v0.25.0` (`workspace.package.version = "0.25.0-alpha.1"`; tag `v0.25.0-alpha.1` / `v0.25.0` only after all 8 tasks pass verification)

**Goal:** Enable `TeamEnforced` Linux nodes to operate without Feishu by adding administrator-issued one-time device pairing codes (via host CLI and admin HTTP/Web), 1-step atomic redemption into existing `team_api_tokens`, and `HttpOnly` cookie sessions with CSRF protection for Team Web while keeping Bearer tokens for future mobile app and CLI clients.

**Architecture:** Extend `AuthProfileConfig` with an optional `public_origin` so `TeamIngress` no longer depends on `feishu.login.redirect_uri`. Add a dedicated `team_pairing_codes` SQLite table with a disable-user revocation trigger and extend `TeamLoginStorePort` / `TeamAuthService` to atomically issue, list, revoke, and redeem pairing codes (recording `team_audit_events` in the same transaction) while reusing `team_api_tokens`. Update `team_auth.rs` HTTP middleware to accept Bearer or `zen_team_session` `HttpOnly` cookies (enforcing `Origin` + `X-Zen-Requested-With: web` on cookie writes) and update Team Web UI to restore sessions on load and allow pairing-code login and admin code issuance.

**Tech Stack:** Rust (edition 2021), Axum 0.7, SQLx 0.8 (SQLite), `getrandom`, `sha2`, `url`, `uuid`, `time`, vanilla JS/HTML (embedded Team Web assets).

**Design Reference:** `docs/plans/2026-11-24-team-pairing-auth-design.md`

---

### Task 1: Add `auth.public_origin` Configuration and Decouple `TeamIngress` Origin Resolution

**Files:**
- Modify: `crates/zen-agent-core/src/local_profile.rs:162-190` and `:575-605`
- Modify: `bins/zen-agent-service/src/team_auth.rs:191-260`
- Test: `crates/zen-agent-core/tests/local_profile_smoke.rs` (or existing config unit tests in `crates/zen-agent-core/src/local_profile.rs`)
- Test: `bins/zen-agent-service/tests/team_auth.rs`

**Step 1: Write the failing tests**

Add a unit test in `crates/zen-agent-core/src/local_profile.rs` (inside `#[cfg(test)]`) verifying `public_origin` validation, and an integration test in `bins/zen-agent-service/tests/team_auth.rs` verifying `TeamIngress::from_config` succeeds with `TeamEnforced` + `public_origin` and `feishu: None`:

```rust
// In crates/zen-agent-core/src/local_profile.rs (#[cfg(test)])
#[test]
fn auth_public_origin_accepts_https_and_rejects_paths_or_mismatch() {
    let mut auth = AuthProfileConfig::default();
    auth.public_origin = Some("https://zen.internal.example.com:8443".into());
    auth.validate().expect("valid https origin");

    auth.public_origin = Some("http://127.0.0.1:8089".into());
    auth.validate().expect("valid loopback http origin");

    for bad in [
        "http://zen.internal.example.com",
        "https://zen.internal.example.com/team/",
        "https://zen.internal.example.com?a=1",
        "https://user:pass@zen.internal.example.com",
        "not-a-url",
    ] {
        auth.public_origin = Some(bad.into());
        assert!(auth.validate().is_err(), "expected {bad} to fail");
    }
}
```

```rust
// In bins/zen-agent-service/tests/team_auth.rs
#[tokio::test]
async fn team_ingress_uses_public_origin_without_feishu_config() -> anyhow::Result<()> {
    let (_dir, store) = temp_team_store().await?;
    let ingress = TeamIngress::authentication_only_with_origin(
        None,
        Some("https://zen.internal.example.com"),
        store,
        None,
    )
    .await?;
    assert!(ingress.team_enforced());
    assert_eq!(ingress.origin(), "https://zen.internal.example.com");

    // Host/Origin mismatch rejected; configured origin accepted on /health/live
    let app = team_http_router(ingress);
    let ok = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health/live")
                .header("host", "zen.internal.example.com")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(ok.status(), StatusCode::OK);

    // Feishu login route returns 503 when Feishu is not configured
    let feishu = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/device/start")
                .header("host", "zen.internal.example.com")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"device_kind":"web","label":"x"}"#))?,
        )
        .await?;
    assert_eq!(feishu.status(), StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}
```

**Step 2: Run tests to verify they fail**

Run:
```bash
cargo test --locked -p zen-agent-core auth_public_origin_accepts_https_and_rejects_paths_or_mismatch
cargo test --locked -p zen-agent-service --test team_auth team_ingress_uses_public_origin_without_feishu_config
```
Expected: FAIL with compile errors (`no field public_origin on AuthProfileConfig`, `no function authentication_only_with_origin`).

**Step 3: Write minimal implementation**

In `crates/zen-agent-core/src/local_profile.rs`:
1. Add `#[serde(default)] pub public_origin: Option<String>` to `AuthProfileConfig`.
2. Add `pub fn validate(&self) -> Result<()>` on `AuthProfileConfig` that calls `validate_public_origin`:
   ```rust
   pub fn validate_public_origin(raw: &str) -> Result<String> {
       let url = url::Url::parse(raw).context("auth.public_origin must be a valid URL")?;
       let is_https = url.scheme() == "https";
       let is_loopback_http = url.scheme() == "http"
           && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
       anyhow::ensure!(
           is_https || is_loopback_http,
           "auth.public_origin must use https (or loopback http for development)"
       );
       anyhow::ensure!(
           url.username().is_empty()
               && url.password().is_none()
               && (url.path().is_empty() || url.path() == "/")
               && !raw.ends_with('/')
               && url.query().is_none()
               && url.fragment().is_none(),
           "auth.public_origin must be a bare origin without path, query, fragment, or credentials"
       );
       Ok(url.origin().ascii_serialization())
   }
   ```
3. In `LocalProfileConfig::validate`, call `if let Some(auth) = &self.auth { auth.validate()?; }` and if both `auth.public_origin` and `feishu.login.redirect_uri` exist, assert their origins match.

In `bins/zen-agent-service/src/team_auth.rs`:
1. Expose `pub(crate) fn auth(&self) -> Option<&Arc<TeamAuthService>>` and `pub(crate) fn origin(&self) -> &str` on `TeamIngress`.
2. Keep `pub async fn authentication_only(...)` delegating to `pub async fn authentication_only_with_origin(feishu, public_origin: Option<&str>, store, bridge_ref)`.
3. Resolve `origin`: validate `public_origin` if present; if `feishu.login` is also present, ensure `feishu_origin == configured_origin` (else bail `auth.public_origin mismatches feishu.login.redirect_uri`); if neither is present, default to `"https://localhost"`.
4. Update `TeamIngress::from_config` to pass `config.auth.as_ref().and_then(|a| a.public_origin.as_deref())`.
5. Update `start` / `confirm_page` handlers so that when `auth.has_oauth_provider()` is `false`, they return `503 login_not_configured` (rather than `400`).

**Step 4: Run tests to verify they pass**

Run:
```bash
cargo test --locked -p zen-agent-core auth_public_origin_accepts_https_and_rejects_paths_or_mismatch
cargo test --locked -p zen-agent-service --test team_auth team_ingress_uses_public_origin_without_feishu_config
```
Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-core/src/local_profile.rs bins/zen-agent-service/src/team_auth.rs bins/zen-agent-service/tests/team_auth.rs
git commit -m "feat(team): add auth.public_origin and allow TeamIngress without Feishu"
```

---

### Task 2: Extend `TeamLoginStorePort` with Pairing Code Records and Store Contract

**Files:**
- Modify: `crates/zen-agent-ports/src/team_iam.rs:125-181`
- Modify: `crates/zen-agent-ports/src/lib.rs` (re-export new pairing DTOs)

**Step 1: Write the failing test**

Add a compile/contract test in `crates/zen-agent-ports/tests/team_iam_ports_smoke.rs` (or an inline `#[cfg(test)]` test in `crates/zen-agent-ports/src/team_iam.rs`) asserting the pairing DTO fields and default trait methods exist:

```rust
#[test]
fn pairing_port_types_expose_expected_fields() {
    let record = NewTeamPairingCode {
        pairing_id: "pair-1".into(),
        code_hash: "a".repeat(64),
        user_id: UserId(uuid::Uuid::new_v4()),
        issued_by: None,
        allowed_device_kind: Some("mobile".into()),
        label: "Phone".into(),
        expires_at: 2000,
        created_at: 1400,
    };
    assert_eq!(record.allowed_device_kind.as_deref(), Some("mobile"));
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test --locked -p zen-agent-ports pairing_port_types_expose_expected_fields`
Expected: FAIL (`cannot find struct NewTeamPairingCode`).

**Step 3: Write minimal implementation**

In `crates/zen-agent-ports/src/team_iam.rs`:
1. Add structs:
   ```rust
   #[derive(Debug, Clone)]
   pub struct NewTeamPairingCode {
       pub pairing_id: String,
       pub code_hash: String,
       pub user_id: UserId,
       pub issued_by: Option<UserId>,
       pub allowed_device_kind: Option<String>,
       pub label: String,
       pub expires_at: i64,
       pub created_at: i64,
   }

   #[derive(Debug, Clone, serde::Serialize)]
   pub struct TeamPairingCodeSummary {
       pub pairing_id: String,
       pub user_id: UserId,
       pub issued_by: Option<UserId>,
       pub allowed_device_kind: Option<String>,
       pub label: String,
       pub created_at: i64,
       pub expires_at: i64,
       pub redeemed_at: Option<i64>,
       pub revoked_at: Option<i64>,
   }

   #[derive(Debug, Clone)]
   pub struct RedeemedTeamPairing {
       pub pairing_id: String,
       pub user_id: UserId,
   }
   ```
2. Add 4 methods with default `bail!("team.pairing.unavailable")` implementations onto `TeamLoginStorePort` (so any test fake implementing `TeamLoginStorePort` keeps compiling):
   - `async fn insert_pairing_code(&self, code: &NewTeamPairingCode, max_active_per_user: usize, now: i64) -> Result<()>`
   - `async fn list_pairing_codes(&self, user_id: &UserId, limit: usize) -> Result<Vec<TeamPairingCodeSummary>>`
   - `async fn revoke_pairing_code(&self, pairing_id: &str, actor_user_id: Option<UserId>, now: i64) -> Result<bool>`
   - `async fn redeem_pairing_code(&self, code_hash: &str, device_kind: &str, label: &str, token: &TeamApiToken, now: i64) -> Result<Option<RedeemedTeamPairing>>`
3. Re-export `NewTeamPairingCode`, `TeamPairingCodeSummary`, `RedeemedTeamPairing` from `crates/zen-agent-ports/src/lib.rs`.

**Step 4: Run test to verify it passes**

Run: `cargo test --locked -p zen-agent-ports pairing_port_types_expose_expected_fields`
Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-ports/src/team_iam.rs crates/zen-agent-ports/src/lib.rs
git commit -m "feat(ports): extend TeamLoginStorePort with pairing code operations"
```

---

### Task 3: Install `team_pairing_codes` SQLite Schema, Disable Trigger, and Atomic Store Implementation

**Files:**
- Modify: `crates/zen-agent-adapters/src/sqlite/team_schema.rs:120-170`
- Modify: `crates/zen-agent-adapters/src/sqlite/team_login_store.rs:1-148`
- Test: `crates/zen-agent-adapters/tests/team_pairing_store.rs` (Create)

**Step 1: Write the failing tests**

Create `crates/zen-agent-adapters/tests/team_pairing_store.rs` covering:
1. `pairing_code_redeems_once_and_mints_valid_token` (first redeem succeeds, second fails with `None`, minted token passes `token_user`).
2. `pairing_code_concurrent_redeem_issues_only_one_token` (two concurrent `tokio::join!` redeems on same code -> exactly 1 `Some` and 1 `None`).
3. `pairing_code_enforces_expiry_device_kind_revocation_and_max_active_limit` (5 active max -> 6th fails with `team.pairing.limit_reached`; expired/revoked/wrong `device_kind` -> `Ok(None)`).
4. `disabling_user_revokes_active_pairing_codes_permanently` (issue code -> `set_user_enabled(false)` -> re-enable `set_user_enabled(true)` -> old code still returns `Ok(None)` because trigger set `revoked_at`, never revives).
5. `pairing_lifecycle_appends_redacted_audit_events` (assert `team_audit_events` receives `team.pairing.issued`, `team.pairing.redeemed`, `team.pairing.revoked` and zero occurrences of raw code/token).

**Step 2: Run tests to verify they fail**

Run: `cargo test --locked -p zen-agent-adapters --test team_pairing_store`
Expected: FAIL (`team.pairing.unavailable` or missing table `team_pairing_codes`).

**Step 3: Write minimal implementation**

1. In `crates/zen-agent-adapters/src/sqlite/team_schema.rs`:
   - Create `team_pairing_codes` table and index `team_pairing_codes_by_user`.
   - Inside the `BEGIN IMMEDIATE` trigger block, add independent trigger `team_revoke_disabled_user_pairings`:
     ```sql
     CREATE TRIGGER IF NOT EXISTS team_revoke_disabled_user_pairings
     AFTER UPDATE OF enabled ON team_users WHEN NEW.enabled=0
     BEGIN
         UPDATE team_pairing_codes SET revoked_at=unixepoch()
             WHERE user_id=NEW.user_id AND redeemed_at IS NULL AND revoked_at IS NULL;
     END;
     UPDATE team_pairing_codes SET revoked_at=unixepoch()
         WHERE redeemed_at IS NULL AND revoked_at IS NULL
           AND user_id IN (SELECT user_id FROM team_users WHERE enabled=0);
     ```
2. In `crates/zen-agent-adapters/src/sqlite/team_login_store.rs`, implement the 4 new `TeamLoginStorePort` methods:
   - `insert_pairing_code`: `BEGIN IMMEDIATE`; verify target user exists, `enabled = 1`, and `user_id != local_single_user()` (else bail `team.pairing.user_disabled` / `team.pairing.user_not_found`); count active codes (`WHERE user_id = ? AND redeemed_at IS NULL AND revoked_at IS NULL AND expires_at > ?`) and `ensure!(active < max_active_per_user, "team.pairing.limit_reached")`; `INSERT INTO team_pairing_codes ...`; append `TeamAuditEvent` with `reason_code = "team.pairing.issued"` via `super::append_team_audit_in_tx(&mut tx, &event).await?`; commit.
   - `list_pairing_codes`: `SELECT ... FROM team_pairing_codes WHERE user_id = ? ORDER BY created_at DESC LIMIT ?`.
   - `revoke_pairing_code`: `BEGIN IMMEDIATE`; `UPDATE team_pairing_codes SET revoked_at = ? WHERE pairing_id = ? AND redeemed_at IS NULL AND revoked_at IS NULL RETURNING user_id`; if updated, append `team.pairing.revoked` audit event in tx; commit and return `Ok(updated)`.
   - `redeem_pairing_code`: `BEGIN IMMEDIATE`; run atomic conditional `UPDATE team_pairing_codes SET redeemed_at = ? WHERE code_hash = ? AND redeemed_at IS NULL AND revoked_at IS NULL AND expires_at > ? AND (allowed_device_kind IS NULL OR allowed_device_kind = ?) AND EXISTS(SELECT 1 FROM team_users WHERE user_id = team_pairing_codes.user_id AND enabled = 1) RETURNING pairing_id, user_id, label`; if `None`, commit and return `Ok(None)`; otherwise resolve `final_label` (non-empty caller label else row label else `device_kind`), `INSERT INTO team_api_tokens(token_hash, user_id, label, device_kind, expires_at) VALUES(...)`, append `team.pairing.redeemed` audit event in tx, commit and return `Ok(Some(RedeemedTeamPairing { pairing_id, user_id }))`.

**Step 4: Run tests to verify they pass**

Run: `cargo test --locked -p zen-agent-adapters --test team_pairing_store`
Expected: PASS (all 5 tests green).

**Step 5: Commit**

```bash
git add crates/zen-agent-adapters/src/sqlite/team_schema.rs crates/zen-agent-adapters/src/sqlite/team_login_store.rs crates/zen-agent-adapters/tests/team_pairing_store.rs
git commit -m "feat(adapters): add SQLite team_pairing_codes table, trigger, and atomic store"
```

---

### Task 4: Implement Pairing Code Logic in `TeamAuthService` (`zen-agent-app`)

**Files:**
- Modify: `crates/zen-agent-app/src/team_auth.rs:1-233`
- Test: `crates/zen-agent-app/src/team_auth.rs` (inline `#[cfg(test)]`) or `crates/zen-agent-app/tests/team_pairing_auth.rs` (Create)

**Step 1: Write the failing tests**

Create `crates/zen-agent-app/tests/team_pairing_auth.rs` testing:
1. `issue_and_redeem_pairing_code_for_web_and_mobile` (`issue_pairing_code` produces `zen_pair_<32 hex>`, `ttl_secs` defaults to 600, `redeem_pairing_code` works for `"mobile"` and `"web"`, rejects malformed codes and invalid `device_kind`).
2. `ttl_and_label_validation_enforced` (`ttl_secs < 60` or `> 3600` fails; control chars or >128 bytes label fails).
3. `has_oauth_provider_reflects_optional_provider` (`false` when `provider: None`, `true` when `Some`).

**Step 2: Run tests to verify they fail**

Run: `cargo test --locked -p zen-agent-app --test team_pairing_auth`
Expected: FAIL (`no method named issue_pairing_code`).

**Step 3: Write minimal implementation**

In `crates/zen-agent-app/src/team_auth.rs`:
1. Add helper `fn valid_device_kind(kind: &str) -> bool { matches!(kind, "web" | "mobile" | "cli" | "tui" | "acp") }` and update `start()` to use it as well.
2. Add `pub fn has_oauth_provider(&self) -> bool { self.provider.is_some() }`.
3. Add DTOs:
   ```rust
   pub struct IssuedPairingCode {
       pub pairing_id: String,
       pub pairing_code: String,
       pub user_id: UserId,
       pub allowed_device_kind: Option<String>,
       pub label: String,
       pub expires_at: i64,
       pub expires_in: u32,
   }

   pub struct RedeemedDeviceToken {
       pub pairing_id: String,
       pub token: String,
       pub user_id: UserId,
       pub expires_in: u32,
   }
   ```
4. Implement on `TeamAuthService`:
   - `pub async fn issue_pairing_code(&self, target_user_id: UserId, issued_by: Option<UserId>, allowed_device_kind: Option<&str>, label: &str, ttl_secs: Option<u32>) -> Result<IssuedPairingCode>`:
     - Validate `ttl = ttl_secs.unwrap_or(600)` in `60..=3600`, `allowed_device_kind` (if `Some`) passes `valid_device_kind`, `label.len() <= 128 && !label.chars().any(char::is_control)`.
     - Generate `pairing_id = uuid::Uuid::new_v4().to_string()` and 16 random bytes (32 hex) -> `pairing_code = format!("zen_pair_{hex}")`.
     - Call `self.store.insert_pairing_code(&record, 5, created_at).await?`.
   - `pub async fn list_pairing_codes(&self, target_user_id: UserId, limit: usize) -> Result<Vec<TeamPairingCodeSummary>>` (clamp `limit` to `1..=50`).
   - `pub async fn revoke_pairing_code(&self, pairing_id: &str, actor_user_id: Option<UserId>) -> Result<bool>` (validate UUID format).
   - `pub async fn redeem_pairing_code(&self, pairing_code: &str, device_kind: &str, label: &str) -> Result<RedeemedDeviceToken>`:
     - Validate `pairing_code` starts with `"zen_pair_"` and suffix is 32 lowercase ASCII hex digits (accept uppercase hex by normalizing suffix or strict hex check; normalize ASCII lowercase after prefix check for ergonomic manual entry).
     - Validate `valid_device_kind(device_kind)` and `label` length/control chars.
     - Mint `token = format!("zen_{}", random_secret()?)`, `expires_in = 30 * 86400`, call `self.store.redeem_pairing_code(&credential_hash(&normalized), device_kind, label.trim(), &record, now()).await?`.
     - If `None`, `anyhow::bail!("team.pairing.invalid_code")`.

**Step 4: Run tests to verify they pass**

Run: `cargo test --locked -p zen-agent-app --test team_pairing_auth`
Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/team_auth.rs crates/zen-agent-app/tests/team_pairing_auth.rs
git commit -m "feat(app): add pairing code issuance, revocation, and redemption to TeamAuthService"
```

---

### Task 5: Add Host CLI Bootstrap Commands (`team-admin issue-pairing-code` / `revoke-pairing-code`)

**Files:**
- Modify: `bins/zen-agent-service/src/team_admin.rs:14-160`
- Test: `bins/zen-agent-service/tests/team_auth.rs` (or `bins/zen-agent-service/tests/team_admin_pairing.rs`)

**Step 1: Write the failing test**

Add a test in `bins/zen-agent-service/tests/team_auth.rs` invoking `team_admin::run` with `TeamAdminCommand::IssuePairingCode` and `TeamAdminCommand::RevokePairingCode` (or spawning the binary / calling `TeamAuthService` against the same SQLite file to verify the issued code redeems into a valid token and revoked code fails).

**Step 2: Run test to verify it fails**

Run: `cargo test --locked -p zen-agent-service --test team_auth team_admin_issue_and_revoke_pairing_code`
Expected: FAIL (`no variant named IssuePairingCode`).

**Step 3: Write minimal implementation**

In `bins/zen-agent-service/src/team_admin.rs`:
1. Add subcommands to `TeamAdminCommand`:
   ```rust
   /// Issue a short-lived one-time pairing code for host bootstrap or recovery.
   IssuePairingCode {
       #[arg(long)]
       user_id: String,
       #[arg(long)]
       device_kind: Option<String>,
       #[arg(long, default_value = "")]
       label: String,
       #[arg(long, default_value_t = 600)]
       ttl_secs: u32,
   },
   /// Revoke an unredeemed pairing code.
   RevokePairingCode {
       #[arg(long)]
       pairing_id: String,
   },
   ```
2. Handle both variants in `team_admin::run` by wrapping `Arc::new(store)` in `TeamAuthService::new(store.clone(), store, None)`? **Important:** Do **not** call `TeamAuthService::new` in `team_admin` because `TeamAuthService::new` calls `store.invalidate_login_requests()` which would clear in-flight logins on a live service! Instead, add a side-effect-free constructor `TeamAuthService::for_pairing_admin(store, members)` (does not touch `team_login_requests`), call `issue_pairing_code` / `revoke_pairing_code`, and print structured lines (`pairing_id: ...`, `user_id: ...`, `pairing_code: ...`, `expires_at: ...`, `expires_in: ...`).

**Step 4: Run test to verify it passes**

Run: `cargo test --locked -p zen-agent-service --test team_auth team_admin_issue_and_revoke_pairing_code`
Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/team_auth.rs bins/zen-agent-service/src/team_admin.rs bins/zen-agent-service/tests/team_auth.rs
git commit -m "feat(service): add team-admin issue-pairing-code and revoke-pairing-code commands"
```

---

### Task 6: Add Admin HTTP Endpoints for Pairing Codes (`/api/v1/team/.../pairing-codes`)

**Files:**
- Modify: `bins/zen-agent-service/src/team_management.rs:15-65` and append handlers
- Test: `bins/zen-agent-service/tests/team_auth.rs`

**Step 1: Write the failing test**

Add an integration test in `bins/zen-agent-service/tests/team_auth.rs`:
- `admin_pairing_code_endpoints_enforce_role_and_manage_lifecycle`:
  - `OrgRole::Member` calling `POST /api/v1/team/users/:id/pairing-codes`, `GET .../pairing-codes`, or `DELETE /api/v1/team/pairing-codes/:pid` gets `403`.
  - `OrgRole::Admin` calls `POST /api/v1/team/users/:id/pairing-codes` -> `201 Created`, body contains `pairing_id`, `pairing_code` (`zen_pair_...`), `expires_at`, `expires_in`, `qr_payload` (`{ "origin": "...", "pairing_code": "..." }`).
  - `GET /api/v1/team/users/:id/pairing-codes` returns list containing `pairing_id` and **never** contains `pairing_code`.
  - `DELETE /api/v1/team/pairing-codes/:pid` returns `204 No Content`; subsequent `GET` shows `revoked_at` non-null.

**Step 2: Run test to verify it fails**

Run: `cargo test --locked -p zen-agent-service --test team_auth admin_pairing_code_endpoints_enforce_role_and_manage_lifecycle`
Expected: FAIL (`403 team.migration_required` fallback because routes do not exist yet).

**Step 3: Write minimal implementation**

In `bins/zen-agent-service/src/team_management.rs`:
1. Register routes in `router()`:
   ```rust
   .route(
       "/api/v1/team/users/:user_id/pairing-codes",
       get(list_pairing_codes).post(issue_pairing_code),
   )
   .route(
       "/api/v1/team/pairing-codes/:pairing_id",
       axum::routing::delete(revoke_pairing_code),
   )
   ```
2. Enforce `ensure!(actor.org_role() == OrgRole::Admin, "team.admin.required")` in all three handlers.
3. Strict `#[serde(deny_unknown_fields)]` request body for `POST`:
   ```rust
   #[derive(Deserialize)]
   #[serde(deny_unknown_fields)]
   struct IssuePairingCodeInput {
       device_kind: Option<String>,
       #[serde(default)]
       label: String,
       ttl_secs: Option<u32>,
   }
   ```
4. Map errors cleanly in `response()`: `team.pairing.limit_reached` -> `409 Conflict` (or `429`), `team.pairing.user_not_found` / `team.pairing.not_found` -> `404`, `team.pairing.user_disabled` / `team.pairing.invalid_*` -> `400`.
5. Include `qr_payload: serde_json::json!({ "origin": s.origin(), "pairing_code": issued.pairing_code })` in the `201` response so Team Web can render a scannable QR code for the future mobile app.

**Step 4: Run test to verify it passes**

Run: `cargo test --locked -p zen-agent-service --test team_auth admin_pairing_code_endpoints_enforce_role_and_manage_lifecycle`
Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-service/src/team_management.rs bins/zen-agent-service/tests/team_auth.rs
git commit -m "feat(service): add admin HTTP endpoints to issue, list, and revoke pairing codes"
```

---

### Task 7: Add `POST /auth/pairing/redeem`, Web `HttpOnly` Cookie Auth, CSRF Enforcement, and Logout Cookie Clearing

**Files:**
- Modify: `bins/zen-agent-service/src/team_auth.rs:55-65`, `:545-700`, `:830-845`
- Test: `bins/zen-agent-service/tests/team_auth.rs`

**Step 1: Write the failing tests**

Add comprehensive HTTP security & lifecycle tests in `bins/zen-agent-service/tests/team_auth.rs`:
1. `pairing_redeem_web_sets_httponly_cookie_and_authenticates_subsequent_requests`:
   - `POST /auth/pairing/redeem` (`device_kind: "web"`, valid `Origin` + `X-Zen-Requested-With: web`) -> `200`, JSON has `auth_mode: "cookie"` and **no** `token` field; `Set-Cookie` contains `zen_team_session=zen_...`, `HttpOnly`, `SameSite=Strict`, `Path=/`, and `Secure` (for `https://` origin).
   - `GET /api/v1/me` with that Cookie -> `200` with expected `user_id` and `org_role`.
   - `POST /api/v1/team/users` with Cookie + `Origin` + `X-Zen-Requested-With: web` -> `201`.
2. `cookie_csrf_and_smuggling_defenses_block_unsafe_requests`:
   - `POST /auth/pairing/redeem` (`device_kind: "web"`) without `Origin` or without `X-Zen-Requested-With: web` -> `403`.
   - Cookie-authenticated `POST` without `Origin` -> `403`.
   - Cookie-authenticated `POST` with `Origin` but without `X-Zen-Requested-With: web` -> `403`.
   - Duplicate `zen_team_session` cookies in request -> `401`.
   - Invalid/expired/reused pairing code -> `400 invalid_pairing_code` (response body never echoes submitted code).
3. `cookie_logout_revokes_token_and_clears_cookie`:
   - `POST /auth/token/revoke` with Cookie + `Origin` + `X-Zen-Requested-With: web` -> `204`, `Set-Cookie` has `zen_team_session=;` and `Max-Age=0`; reusing the old Cookie returns `401`.
4. `pairing_redeem_mobile_and_cli_returns_bearer_without_cookie`:
   - `POST /auth/pairing/redeem` (`device_kind: "mobile"`) -> `200`, JSON has `token: "zen_..."` and `auth_mode: "bearer"`, no `Set-Cookie` header; `GET /api/v1/me` with `Authorization: Bearer <token>` -> `200`.

**Step 2: Run tests to verify they fail**

Run: `cargo test --locked -p zen-agent-service --test team_auth pairing_redeem_`
Expected: FAIL (`403 team.migration_required` on `/auth/pairing/redeem`).

**Step 3: Write minimal implementation**

In `bins/zen-agent-service/src/team_auth.rs`:
1. Add `const SESSION_COOKIE: &str = "zen_team_session";` and generalize `named_cookie(headers: &HeaderMap, target: &str) -> Option<&str>` (preserving duplicate-cookie rejection).
2. Add helper `fn session_cookie_header(origin: &str, value: &str, max_age: u32) -> http::HeaderValue` that formats `zen_team_session={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}` plus `; Secure` whenever `origin.starts_with("https://")`.
3. Register `.route("/auth/pairing/redeem", post(redeem_pairing))` in `team_http_router` and add `("POST", "/auth/pairing/redeem")` to the `public` allowlist in `http_authorize`.
4. Update `http_authorize` credential resolution:
   - Try `bearer(request.headers())` first (`via_cookie = false`);
   - Else try `named_cookie(request.headers(), SESSION_COOKIE)` (`via_cookie = true`);
   - If `via_cookie && !matches!(request.method(), &http::Method::GET | &http::Method::HEAD)`:
     - Require `request.headers().get("origin").and_then(|v| v.to_str().ok()) == Some(ingress.origin.as_str())` AND `request.headers().get("x-zen-requested-with").and_then(|v| v.to_str().ok()) == Some("web")`; else return `failure(StatusCode::FORBIDDEN, "request_not_permitted")`.
   - Authenticate via `auth.authenticate(token, ExecutionOrigin::RemoteHttp)`, insert `TeamTokenHash` and `ActorContext`.
5. Implement `redeem_pairing`:
   - Parse `#[serde(deny_unknown_fields)] struct RedeemPairingInput { pairing_code: String, device_kind: String, #[serde(default)] label: String }`.
   - If `input.device_kind == "web"`, enforce `Origin == ingress.origin` AND `X-Zen-Requested-With == "web"`, else `403 request_not_permitted`.
   - Call `auth.redeem_pairing_code(&input.pairing_code, &input.device_kind, &input.label).await`; on error return `failure(StatusCode::BAD_REQUEST, "invalid_pairing_code")`.
   - On success: if `web`, attach `Set-Cookie` via `session_cookie_header(&s.origin, &redeemed.token, redeemed.expires_in)` and return `{ "user_id", "expires_in", "auth_mode": "cookie" }`; otherwise return `{ "token", "user_id", "expires_in", "auth_mode": "bearer" }`.
6. Update `revoke`: accept token from `bearer(&headers)` or `named_cookie(&headers, SESSION_COOKIE)`; revoke in `auth.revoke(token)`; if revoked via cookie, attach `session_cookie_header(&s.origin, "", 0)` on the `204 No Content` response.

**Step 4: Run tests to verify they pass**

Run: `cargo test --locked -p zen-agent-service --test team_auth`
Expected: PASS (all new pairing/cookie/CSRF tests AND all existing Feishu OAuth tests green).

**Step 5: Commit**

```bash
git add bins/zen-agent-service/src/team_auth.rs bins/zen-agent-service/tests/team_auth.rs
git commit -m "feat(service): add pairing code redemption, HttpOnly cookie auth, and CSRF guards"
```

---

### Task 8: Update Team Web UI, Deployment Preflight Docs, and Run Full Verification Suite

**Files:**
- Modify: `bins/zen-agent-service/assets/team/index.html:20-26`
- Modify: `bins/zen-agent-service/assets/team/app.js:1-60`, `:354-370`, `:432-461`
- Modify: `packaging/team/README.md` (document Feishu-free bootstrap with `auth.public_origin` and `team-admin issue-pairing-code`)
- Test: `bins/zen-agent-service/tests/team_auth.rs` (verify Team Web public assets still serve cleanly and no Feishu-only blocker exists in `team_deployment::check`)

**Step 1: Write the failing test**

Add a test in `bins/zen-agent-service/tests/team_auth.rs` (or `team_deployment_preflight.rs`) verifying:
1. A Team profile with `auth.mode = "team_enforced"`, `auth.public_origin = "https://zen.internal.example.com"`, and **no** `[feishu]` section passes `resolve_service_config` and `team_mode(&config) == Ok(true)`.
2. `GET /team/` and `GET /team/app.js` return `200` and `app.js` uses `X-Zen-Requested-With` / `/auth/pairing/redeem` with `credentials:'same-origin'`.

**Step 2: Run test to verify it fails**

Run: `cargo test --locked -p zen-agent-service --test team_auth team_web_and_profile_work_without_feishu`
Expected: FAIL (until `index.html` and `app.js` are updated).

**Step 3: Write minimal implementation**

1. Update `bins/zen-agent-service/assets/team/index.html`:
   - Update sidebar version badge from `TEAM / v0.23` to `TEAM / v0.25`.
   - Primary login section (`id="login"`): heading `使用一次性配对码登录`, form with pairing code input (`id="pairing-code"`, `autocomplete="one-time-code"`), optional device label input (`id="pairing-label"`, default `团队工作台`), submit button `验证并登录`.
   - Optional secondary `<details id="feishu-login">` block wrapping the existing `#start-login` and `#device` elements so Feishu OAuth remains accessible when configured.
2. Update `bins/zen-agent-service/assets/team/app.js`:
   - Remove the in-memory `token` variable.
   - Change `fetch` options from `credentials:'omit'` to `credentials:'same-origin'`, and for any non-GET/HEAD method set header `'X-Zen-Requested-With': 'web'`.
   - On page init, call `restoreSession()` (`GET /api/v1/me` silently): if 200, populate identity and render `overview`; if 401, show `#login`.
   - Wire pairing-code form submit -> `POST /auth/pairing/redeem` with `{ pairing_code, device_kind: 'web', label }` -> on 200 call `restoreSession()` and clear input.
   - In `members(root)` admin view: for each enabled user, add a `生成配对码` button calling `POST /api/v1/team/users/${user.user_id}/pairing-codes` (with optional `device_kind` selector: 不限 / Web / 手机 App / CLI) and displaying a one-time panel showing `pairing_code`, expiry time, copy button, and active codes list with `撤销` buttons (`DELETE /api/v1/team/pairing-codes/${id}`).
   - Keep `logout` button calling `POST /auth/token/revoke` then `clearLogin('已退出登录')`.
3. Update `packaging/team/README.md` with a concise "无飞书纯内网启动" section showing:
   - `service.json` snippet with `auth.mode = "team_enforced"` and `auth.public_origin = "https://..."` (no `feishu` section);
   - Host bootstrap commands: `team-admin create-user --display-name ... --org-role admin` → `team-admin issue-pairing-code --user-id ... --device-kind web`.

**Step 4: Run tests and workspace checks to verify everything passes**

Run:
```bash
cargo test --locked -p zen-agent-core
cargo test --locked -p zen-agent-ports
cargo test --locked -p zen-agent-adapters --test team_pairing_store
cargo test --locked -p zen-agent-app --test team_pairing_auth
cargo test --locked -p zen-agent-service --test team_auth --test team_governance --test workspace_files
cargo clippy --locked -p zen-agent-core -p zen-agent-ports -p zen-agent-adapters -p zen-agent-app -p zen-agent-service --lib --bins --no-deps
```
Expected: All tests PASS and clippy reports zero errors.

**Step 5: Commit**

```bash
git add bins/zen-agent-service/assets/team/index.html bins/zen-agent-service/assets/team/app.js packaging/team/README.md bins/zen-agent-service/tests/team_auth.rs
git commit -m "feat(team-web): switch default login to pairing codes with HttpOnly cookies and admin issuance UI"
```
