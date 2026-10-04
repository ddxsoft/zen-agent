use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

const CONTRACT: &str = include_str!("fixtures/v0_15_3/compatibility_contract.json");

fn contract() -> Value {
    serde_json::from_str(CONTRACT).expect("parse v0.15.3 compatibility contract")
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_workspace(path: &str) -> String {
    fs::read_to_string(workspace_root().join(path))
        .unwrap_or_else(|error| panic!("read {path}: {error}"))
        .replace("\r\n", "\n")
}

#[test]
fn m1_locks_acp_wire_sdk_and_schema() {
    let contract = contract();

    assert_eq!(contract["release"], json!("v0.15.3-m1"));
    assert_eq!(contract["wire"]["protocolVersion"], json!(1));
    assert_eq!(
        contract["wire"]["sdk"],
        json!("agent-client-protocol@1.2.0")
    );
    assert_eq!(
        contract["wire"]["schema"],
        json!("agent-client-protocol-schema@1.4.0")
    );

    assert!(read_workspace("Cargo.toml").contains(r#"agent-client-protocol = "=1.2.0""#));
    assert!(read_workspace("bins/zen-agent-acp/Cargo.toml")
        .contains("agent-client-protocol.workspace = true"));

    let lock = read_workspace("Cargo.lock");
    assert!(lock.contains("name = \"agent-client-protocol\"\nversion = \"1.2.0\""));
    assert!(lock.contains("name = \"agent-client-protocol-schema\"\nversion = \"1.4.0\""));
}

#[test]
fn m1_supported_surface_matches_production_and_evidence() {
    let contract = contract();

    assert_eq!(
        contract["supported"]["requests"],
        json!(["initialize", "session/new", "session/prompt"])
    );
    assert_eq!(
        contract["supported"]["notifications"],
        json!(["session/cancel"])
    );
    assert_eq!(
        contract["supported"]["serverRequests"],
        json!(["session/request_permission"])
    );
    assert_eq!(
        contract["supported"]["serverNotifications"],
        json!(["session/update"])
    );
    assert_eq!(
        contract["supported"]["inputContent"],
        json!(["text", "resource_link"])
    );
    assert_eq!(
        contract["supported"]["stopReasons"],
        json!(["end_turn", "refusal", "cancelled"])
    );

    let connection = read_workspace("bins/zen-agent-acp/src/connection.rs");
    for marker in [
        "InitializeRequest",
        "NewSessionRequest",
        "PromptRequest",
        "CancelNotification",
        "RequestPermissionRequest",
    ] {
        assert!(connection.contains(marker), "missing ACP marker {marker}");
    }

    let content = read_workspace("bins/zen-agent-acp/src/map/content.rs");
    assert!(content.contains("ContentBlock::Text"));
    assert!(content.contains("ContentBlock::ResourceLink"));

    let tools = read_workspace("bins/zen-agent-acp/src/map/tool_calls.rs");
    assert!(tools.contains("SessionUpdate::ToolCall("));
    assert!(tools.contains("SessionUpdate::ToolCallUpdate"));

    let permission = read_workspace("bins/zen-agent-acp/src/permission.rs");
    assert!(permission.contains("PermissionOptionKind::AllowOnce"));
    assert!(permission.contains("PermissionOptionKind::RejectOnce"));

    let cancel = read_workspace("bins/zen-agent-acp/src/cancel.rs");
    assert!(cancel.contains("turns.cancel_turn(CancelTurnInput"));
    assert!(!cancel.contains("interrupt_session("));

    for value in contract["supported"]["evidence"]
        .as_array()
        .expect("evidence array")
    {
        let path = value.as_str().expect("evidence path");
        assert!(
            workspace_root().join(path).is_file(),
            "missing evidence {path}"
        );
    }
}

fn production_source() -> String {
    fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).expect("read source directory") {
            let path = entry.expect("read source entry").path();
            if path.is_dir() {
                collect(&path, files);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                files.push(path);
            }
        }
    }

    let mut files = Vec::new();
    collect(&workspace_root().join("bins/zen-agent-acp/src"), &mut files);
    files
        .into_iter()
        .map(|path| fs::read_to_string(path).expect("read ACP source"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn m1_deferred_scope_stays_fail_closed_and_uncertified() {
    let contract = contract();
    assert_eq!(
        contract["deferred"]["methods"],
        json!([
            "session/load",
            "session/list",
            "session/resume",
            "session/close",
            "session/delete",
            "$/cancel_request"
        ])
    );
    assert_eq!(
        contract["deferred"]["experimentalClients"],
        json!(["grok-tui", "third-party-vscode-acp-client"])
    );
    assert_eq!(
        contract["deferred"]["unsupportedClients"],
        json!(["visual-studio", "jetbrains"])
    );

    let source = production_source();
    for value in contract["deferred"]["forbiddenProductionMarkers"]
        .as_array()
        .expect("forbidden markers")
    {
        let marker = value.as_str().expect("forbidden marker");
        assert!(!source.contains(marker), "scope leak: {marker}");
    }

    let rejected = [
        read_workspace("bins/zen-agent-acp/src/methods/initialize.rs"),
        read_workspace("bins/zen-agent-acp/src/methods/session_new.rs"),
        read_workspace("bins/zen-agent-acp/src/map/content.rs"),
    ]
    .join("\n");
    for value in contract["deferred"]["rejectionCodes"]
        .as_array()
        .expect("rejection codes")
    {
        let code = value.as_str().expect("rejection code");
        assert!(rejected.contains(code), "missing rejection {code}");
    }

    for value in contract["deferred"]["forbiddenRegistryAssets"]
        .as_array()
        .expect("Registry assets")
    {
        let path = value.as_str().expect("Registry asset");
        assert!(
            !workspace_root().join(path).exists(),
            "Registry asset exists: {path}"
        );
    }
}

#[test]
fn m1_qualification_is_reproducible_and_scoped() {
    let contract = contract();
    assert_eq!(
        contract["qualification"]["focusedTargets"],
        json!([
            "initialize_smoke",
            "content_mapping_smoke",
            "compatibility_fixtures_smoke",
            "multi_turn_continuity_smoke",
            "v0_15_3_boundary_smoke"
        ])
    );
    assert_eq!(
        contract["qualification"]["staticGates"],
        json!([
            "cargo fmt --all -- --check",
            "cargo check -p zen-agent-acp",
            "cargo clippy -p zen-agent-acp --all-targets --no-deps -- -D warnings",
            "git diff --check"
        ])
    );
    assert_eq!(
        contract["qualification"]["releaseOwnerOptional"],
        json!([
            "cargo test --workspace",
            "cargo clippy --workspace --all-targets -- -D warnings"
        ])
    );
    for value in contract["qualification"]["focusedTargets"]
        .as_array()
        .expect("focused targets")
    {
        let target = value.as_str().expect("target name");
        assert!(
            workspace_root()
                .join(format!("bins/zen-agent-acp/tests/{target}.rs"))
                .is_file(),
            "missing focused target {target}"
        );
    }
}

#[test]
fn m2_local_packaging_is_frozen_and_keeps_registry_scope_absent() {
    let contract = contract();
    assert_eq!(
        contract["localPackaging"]["target"],
        json!("zed-custom-agent")
    );
    assert_eq!(
        contract["localPackaging"]["example"],
        json!("integrations/acp/zed.external-agent.example.json")
    );
    assert_eq!(
        contract["localPackaging"]["readme"],
        json!("integrations/acp/README.md")
    );
    assert_eq!(contract["localPackaging"]["agentKey"], json!("zen-agent"));
    assert_eq!(
        contract["localPackaging"]["command"],
        json!("zen-agent-acp")
    );
    assert_eq!(
        contract["localPackaging"]["args"],
        json!(["--endpoint", "http://127.0.0.1:50051"])
    );
    assert_eq!(contract["localPackaging"]["env"], json!({}));

    for value in contract["localPackaging"]["requiredAssets"]
        .as_array()
        .expect("required local assets")
    {
        let path = value.as_str().expect("local asset path");
        assert!(
            workspace_root().join(path).is_file(),
            "missing local asset: {path}"
        );
    }
    for value in contract["localPackaging"]["forbiddenAssets"]
        .as_array()
        .expect("forbidden local assets")
    {
        let path = value.as_str().expect("forbidden local asset");
        assert!(
            !workspace_root().join(path).exists(),
            "out-of-scope local packaging asset exists: {path}"
        );
    }
}

#[test]
fn m3_operator_guide_has_a_service_first_new_thread_journey() {
    let contract = contract();
    let guide_path = contract["operatorDocumentation"]["operatorGuidePath"]
        .as_str()
        .expect("operator guide path");
    let guide = read_workspace(guide_path);

    for value in contract["operatorDocumentation"]["requiredHeadings"]
        .as_array()
        .expect("operator guide headings")
    {
        let heading = value.as_str().expect("operator guide heading");
        assert!(
            guide.contains(heading),
            "missing operator guide heading: {heading}"
        );
    }
    for value in contract["operatorDocumentation"]["successFlow"]
        .as_array()
        .expect("operator success flow")
    {
        let marker = value.as_str().expect("operator success marker");
        assert!(
            guide.contains(marker),
            "missing operator flow marker: {marker}"
        );
    }
}

#[test]
fn m3_operator_guide_keeps_diagnostics_safe_and_client_status_honest() {
    let contract = contract();
    let guide = read_workspace(
        contract["operatorDocumentation"]["operatorGuidePath"]
            .as_str()
            .expect("operator guide path"),
    );

    for section in ["diagnosticHeadings", "requiredDiagnostics", "clientStatus"] {
        for value in contract["operatorDocumentation"][section]
            .as_array()
            .expect("operator documentation strings")
        {
            let marker = value.as_str().expect("operator documentation marker");
            assert!(
                guide.contains(marker),
                "missing operator documentation: {marker}"
            );
        }
    }
    for value in contract["operatorDocumentation"]["forbiddenClaims"]
        .as_array()
        .expect("forbidden claims")
    {
        let claim = value.as_str().expect("forbidden claim");
        assert!(
            !guide.contains(claim),
            "unsupported claim in operator guide: {claim}"
        );
    }
}

#[test]
fn m3_registry_readiness_is_a_gap_checklist_not_a_manifest() {
    let contract = contract();
    let readiness = &contract["registryReadiness"];
    let document = read_workspace(readiness["path"].as_str().expect("readiness path"));

    for section in ["requiredHeadings", "requirements", "gapRows"] {
        for value in readiness[section].as_array().expect("readiness strings") {
            let marker = value.as_str().expect("readiness marker");
            assert!(
                document.contains(marker),
                "missing readiness marker: {marker}"
            );
        }
    }
    for value in readiness["forbiddenClaims"]
        .as_array()
        .expect("readiness claims")
    {
        let claim = value.as_str().expect("forbidden readiness claim");
        assert!(!document.contains(claim), "false Registry claim: {claim}");
    }
}

#[test]
fn m3_documentation_qualification_is_reproducible_and_scoped() {
    let contract = contract();
    let qualification = &contract["operatorDocumentation"]["qualification"];

    assert_eq!(
        qualification["focusedTargets"],
        json!(["v0_15_3_boundary_smoke", "local_client_config_smoke"])
    );
    assert_eq!(
        qualification["staticGates"],
        json!(["cargo fmt --all -- --check", "git diff --check"])
    );
    for value in qualification["requiredFiles"]
        .as_array()
        .expect("M3 required files")
    {
        let path = value.as_str().expect("M3 required file");
        assert!(
            workspace_root().join(path).is_file(),
            "missing M3 file: {path}"
        );
    }
    let readme = read_workspace("integrations/acp/README.md");
    for value in qualification["requiredReadmeLinks"]
        .as_array()
        .expect("M3 README links")
    {
        let link = value.as_str().expect("M3 README link");
        assert!(readme.contains(link), "missing M3 README link: {link}");
    }
}

#[test]
fn m4_adoption_qualification_inventory_is_reproducible() {
    let contract = contract();
    let qualification = &contract["adoptionQualification"];

    assert_eq!(
        qualification["acpTargets"],
        json!([
            "initialize_smoke",
            "session_new_smoke",
            "prompt_stream_smoke",
            "tool_event_mapping_smoke",
            "tool_approval_projection_smoke",
            "permission_runtime_smoke",
            "cancel_runtime_smoke",
            "cancel_race_smoke",
            "multi_turn_continuity_smoke",
            "compatibility_fixtures_smoke",
            "local_client_config_smoke",
            "v0_15_3_boundary_smoke"
        ])
    );
    assert_eq!(
        qualification["affectedTargets"],
        json!([
            "zen-agent-domain::runtime_event_domain_smoke",
            "zen-agent-app::turn_cancellation_smoke",
            "zen-agent-app::tool_turn_loop_smoke",
            "zen-agent-app::tool_approval_runtime_smoke",
            "zen-agent-client::turn_correlation_smoke",
            "zen-agent-service::grpc_smoke cancel_turn",
            "zen-agent-service::grpc_smoke interrupt_session"
        ])
    );
    assert_eq!(
        qualification["manualStatuses"],
        json!(["PASS", "FAIL", "NOT RUN"])
    );
    assert_eq!(
        qualification["optionalGates"],
        json!([
            "cargo test --workspace",
            "cargo clippy --workspace --all-targets -- -D warnings"
        ])
    );
    for value in qualification["acpTargets"].as_array().expect("ACP targets") {
        let target = value.as_str().expect("ACP target");
        assert!(
            workspace_root()
                .join(format!("bins/zen-agent-acp/tests/{target}.rs"))
                .is_file(),
            "missing ACP target: {target}"
        );
    }
}

#[test]
fn m4_evidence_records_every_acp_focused_target() {
    let contract = contract();
    let qualification = &contract["adoptionQualification"];
    let evidence = read_workspace(
        qualification["evidencePath"]
            .as_str()
            .expect("M4 evidence path"),
    );

    for value in qualification["requiredEvidenceHeadings"]
        .as_array()
        .expect("M4 headings")
    {
        let heading = value.as_str().expect("M4 heading");
        assert!(evidence.contains(heading), "missing heading: {heading}");
    }
    for value in qualification["acpTargets"].as_array().expect("ACP targets") {
        let target = value.as_str().expect("ACP target");
        assert!(evidence.contains(target), "missing ACP row: {target}");
    }
}

#[test]
fn m4_evidence_records_affected_and_static_gates() {
    let contract = contract();
    let qualification = &contract["adoptionQualification"];
    let evidence = read_workspace(
        qualification["evidencePath"]
            .as_str()
            .expect("M4 evidence path"),
    );

    for section in ["affectedTargets", "staticGates"] {
        for value in qualification[section].as_array().expect("M4 rows") {
            let marker = value.as_str().expect("M4 marker");
            assert!(evidence.contains(marker), "missing evidence row: {marker}");
        }
    }
}

#[test]
fn m4_evidence_keeps_manual_and_release_claims_honest() {
    let contract = contract();
    let qualification = &contract["adoptionQualification"];
    let evidence = read_workspace(
        qualification["evidencePath"]
            .as_str()
            .expect("M4 evidence path"),
    );
    let manual_row = evidence
        .lines()
        .find(|line| line.contains("| Manual Zed flow |"))
        .expect("missing Manual Zed flow row");

    assert!(
        qualification["manualStatuses"]
            .as_array()
            .expect("manual statuses")
            .iter()
            .any(|status| manual_row.contains(status.as_str().expect("manual status"))),
        "manual Zed flow has no explicit status"
    );
    for value in qualification["optionalGates"]
        .as_array()
        .expect("optional gates")
    {
        let gate = value.as_str().expect("optional gate");
        assert!(evidence.contains(gate), "missing optional gate: {gate}");
    }
    for value in qualification["forbiddenEvidenceClaims"]
        .as_array()
        .expect("forbidden claims")
    {
        let claim = value.as_str().expect("forbidden claim");
        assert!(!evidence.contains(claim), "unsupported claim: {claim}");
    }
    assert!(
        !evidence.contains("Task 3 replaces"),
        "unresolved evidence section"
    );
    assert!(
        !evidence.contains("Task 4 replaces"),
        "unresolved evidence section"
    );
}

#[test]
fn m5_release_closure_contract_freezes_cross_version_evidence() {
    let contract = contract();
    let closure = &contract["releaseClosure"];

    assert_eq!(
        closure["path"],
        json!("docs/architecture/v0.15/v0.15.3/2026-07-21-zen-agent-v0.15.3-release-closure.md")
    );
    assert_eq!(
        closure["evidencePath"],
        contract["adoptionQualification"]["evidencePath"]
    );

    for asset in closure["requiredAssets"]
        .as_array()
        .expect("release closure required assets")
    {
        let path = asset.as_str().expect("release closure asset path");
        assert!(
            workspace_root().join(path).is_file(),
            "missing asset: {path}"
        );
    }
}

#[test]
fn m5_coverage_matrix_links_the_v0_15_3_closure() {
    let contract = contract();
    let closure = &contract["releaseClosure"];
    let matrix = read_workspace("docs/quality/test-coverage-matrix.md");

    for marker in [
        "v0.15.3",
        "v0_15_3_boundary_smoke",
        "local_client_config_smoke",
        contract["adoptionQualification"]["evidencePath"]
            .as_str()
            .expect("M4 evidence path"),
        closure["path"].as_str().expect("release closure path"),
    ] {
        assert!(matrix.contains(marker), "matrix missing marker: {marker}");
    }
}

#[test]
fn m5_release_closure_is_linked_scoped_and_honest() {
    let contract = contract();
    let closure = &contract["releaseClosure"];
    let path = closure["path"].as_str().expect("release closure path");
    let document = read_workspace(path);

    for heading in [
        "# Zen Agent v0.15.3 Release Closure",
        "## Decision and scope",
        "## v0.15 cross-version evidence",
        "## Compatibility and local package",
        "## Qualification status",
        "## Known limitations and non-claims",
        "## Rollback",
        "## Future handoff",
    ] {
        assert!(
            document.contains(heading),
            "missing closure heading: {heading}"
        );
    }
    for marker in [
        "2026-07-17-zen-agent-v0.15.0-release-closure.md",
        "2026-07-19-zen-agent-v0.15.1-release-closure.md",
        "2026-07-20-zen-agent-v0.15.2-release-closure.md",
        "agent-client-protocol 1.2.0",
        "schema 1.4.0",
        "127.0.0.1",
        "empty environment",
        "Zed manual adoption status: NOT RUN",
        "cargo test --workspace | NOT RUN",
        "cargo clippy --workspace --all-targets -- -D warnings | NOT RUN",
        "remove the Zed external-agent entry",
        "future design",
    ] {
        assert!(
            document.contains(marker),
            "missing closure marker: {marker}"
        );
    }
    for claim in [
        "Registry published",
        "Registry ready",
        "authMethods implemented",
        "native VS Code ACP supported",
        "Visual Studio supported",
        "JetBrains supported",
        "workspace-wide qualification PASS",
    ] {
        assert!(
            !document.contains(claim),
            "unsupported closure claim: {claim}"
        );
    }
}

#[test]
fn m5_release_closure_qualification_is_reproducible() {
    let contract = contract();
    let path = contract["releaseClosure"]["path"]
        .as_str()
        .expect("release closure path");
    let document = read_workspace(path);

    for marker in [
        "v0_15_3_boundary_smoke",
        "local_client_config_smoke",
        "compatibility_fixtures_smoke",
        "multi_turn_continuity_smoke",
        "NOT RUN",
    ] {
        assert!(
            document.contains(marker),
            "missing reproducible qualification marker: {marker}"
        );
    }
    assert!(
        !document.contains("TODO"),
        "release closure contains unresolved TODO"
    );
}
