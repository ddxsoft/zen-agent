### Task 2: Add Shared Dual-Ingress Deployment Validation

**Files:**
- Create: `crates/zen-agent-core/src/deployment_ingress.rs`
- Modify: `crates/zen-agent-core/src/lib.rs`
- Modify: `bins/zen-agent-channeld/tests/channeld_config_smoke.rs`

**Interfaces:**
- Produces:
  - `pub struct PublicIngressExposure`
  - `pub struct DualIngressWarning`
  - `pub fn validate_single_public_ingress_per_adapter(exposures: &[PublicIngressExposure]) -> Vec<DualIngressWarning>`

- [ ] **Step 1: Write failing channeld smoke**

Append to `bins/zen-agent-channeld/tests/channeld_config_smoke.rs`:

```rust
#[test]
fn shared_dual_ingress_configuration_is_rejected_or_warned() {
    let warnings = zen_agent_core::validate_single_public_ingress_per_adapter(&[
        zen_agent_core::PublicIngressExposure {
            process: "zen-agent-service".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            route_kind: "legacy_service_http".to_owned(),
            public_enabled: true,
            public_url_summary: Some("https://agent.example.com/feishu/service".to_owned()),
        },
        zen_agent_core::PublicIngressExposure {
            process: "zen-agent-channeld".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            route_kind: "channeld_webhook".to_owned(),
            public_enabled: true,
            public_url_summary: Some("https://agent.example.com/feishu/channeld".to_owned()),
        },
        zen_agent_core::PublicIngressExposure {
            process: "zen-agent-channeld".to_owned(),
            adapter_id: "email.default".to_owned(),
            route_kind: "fixture_email_poll".to_owned(),
            public_enabled: false,
            public_url_summary: None,
        },
    ]);

    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].reason_code, "DUAL_INGRESS_WARNING");
    assert_eq!(warnings[0].adapter_id, "feishu.default");
    assert_eq!(warnings[0].public_route_count, 2);
    let rendered = format!("{warnings:?}");
    assert!(rendered.contains("zen-agent-service"));
    assert!(rendered.contains("zen-agent-channeld"));
    assert!(!rendered.contains("app_secret"));
    assert!(!rendered.contains("verification_token"));
    assert!(!rendered.contains("encrypt_key"));
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("Bearer "));
    assert!(!rendered.contains("raw_payload"));
    assert!(!rendered.contains("raw_response"));
}
```

- [ ] **Step 2: Run RED**

```powershell
cargo test -p zen-agent-channeld --test channeld_config_smoke -- --list
cargo test -p zen-agent-channeld --test channeld_config_smoke shared_dual_ingress_configuration_is_rejected_or_warned -q
```

Expected: fail because the shared validation types do not exist.

- [ ] **Step 3: Implement shared helper**

Create `crates/zen-agent-core/src/deployment_ingress.rs`:

```rust
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicIngressExposure {
    pub process: String,
    pub adapter_id: String,
    pub route_kind: String,
    pub public_enabled: bool,
    pub public_url_summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DualIngressWarning {
    pub reason_code: String,
    pub adapter_id: String,
    pub public_route_count: usize,
    pub process_summaries: Vec<String>,
    pub route_kinds: Vec<String>,
}

pub fn validate_single_public_ingress_per_adapter(
    exposures: &[PublicIngressExposure],
) -> Vec<DualIngressWarning> {
    let mut by_adapter: BTreeMap<&str, Vec<&PublicIngressExposure>> = BTreeMap::new();
    for exposure in exposures.iter().filter(|exposure| exposure.public_enabled) {
        if !exposure.adapter_id.trim().is_empty() {
            by_adapter
                .entry(exposure.adapter_id.as_str())
                .or_default()
                .push(exposure);
        }
    }

    by_adapter
        .into_iter()
        .filter_map(|(adapter_id, routes)| {
            if routes.len() <= 1 {
                return None;
            }
            Some(DualIngressWarning {
                reason_code: "DUAL_INGRESS_WARNING".to_owned(),
                adapter_id: adapter_id.to_owned(),
                public_route_count: routes.len(),
                process_summaries: routes
                    .iter()
                    .map(|route| route.process.clone())
                    .collect(),
                route_kinds: routes
                    .iter()
                    .map(|route| route.route_kind.clone())
                    .collect(),
            })
        })
        .collect()
}
```

- [ ] **Step 4: Export helper**

Modify `crates/zen-agent-core/src/lib.rs`:

```rust
mod compression;
mod deployment_ingress;
mod local_profile;

pub use deployment_ingress::{
    validate_single_public_ingress_per_adapter, DualIngressWarning, PublicIngressExposure,
};
```

Keep existing exports unchanged.

- [ ] **Step 5: Run GREEN**

```powershell
cargo test -p zen-agent-channeld --test channeld_config_smoke -- --list
cargo test -p zen-agent-channeld --test channeld_config_smoke shared_dual_ingress_configuration_is_rejected_or_warned -q
cargo check -p zen-agent-core --all-targets
cargo check -p zen-agent-channeld --all-targets
```

Expected: all commands pass.

- [ ] **Step 6: Commit**

```powershell
git add crates/zen-agent-core/src/deployment_ingress.rs crates/zen-agent-core/src/lib.rs bins/zen-agent-channeld/tests/channeld_config_smoke.rs
git commit -m "feat: add shared dual ingress validation"
```

---

