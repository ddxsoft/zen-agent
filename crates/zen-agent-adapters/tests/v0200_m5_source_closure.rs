#[path = "support/v0200_m5_source_scanner.rs"]
mod source_scanner;

use std::path::PathBuf;

use source_scanner::{scan_fixture, scan_repository, FixtureFile};

const EMPTY: &str = r#"{"schema_revision":"v0.20.0-m5-process-allowlist-v1","entries":[]}"#;

fn error_for(path: &str, source: &str) -> String {
    scan_fixture(&[FixtureFile::new(path, source)], EMPTY)
        .unwrap_err()
        .to_string()
}

#[test]
fn direct_qualified_and_multiline_constructors_are_discovered() {
    for source in [
        "fn run(){ std::process::Command::new(\"x\"); }",
        "fn run(){ tokio::process::Command\n::new(\"x\"); }",
        "use std::process::Command; fn run(){ Command::new(\"x\"); }",
    ] {
        assert!(error_for("crates/x/src/lib.rs", source).contains("unregistered_callsite"));
    }
}

#[test]
fn imported_and_type_aliases_are_normalized() {
    for source in [
        "use tokio::process::Command as TokioCommand; fn run(){ TokioCommand::new(\"x\"); }",
        "type ChildCommand = std::process::Command; fn run(){ ChildCommand::new(\"x\"); }",
    ] {
        assert!(error_for("crates/x/src/lib.rs", source).contains("unregistered_callsite"));
    }
}

#[test]
fn unresolved_macro_and_method_spawn_are_rejected() {
    assert!(error_for(
        "crates/x/src/lib.rs",
        "macro_rules! launch {()=>{std::process::Command::new(\"x\")}} fn run(){launch!();}"
    )
    .contains("unresolved_process_macro"));
    assert!(
        error_for("crates/x/src/lib.rs", "fn run(){ builder.spawn(); }")
            .contains("unresolved_spawn_call")
    );
}

#[test]
fn syntactically_proven_tokio_runtime_task_spawn_is_excluded() {
    scan_fixture(
        &[FixtureFile::new(
            "crates/x/src/lib.rs",
            r#"fn run() {
                if let Ok(executor) = tokio::runtime::Handle::try_current() {
                    executor.spawn(async move {});
                }
            }"#,
        )],
        EMPTY,
    )
    .unwrap();

    assert!(
        error_for("crates/x/src/lib.rs", "fn run(){ executor.spawn(); }")
            .contains("unresolved_spawn_call")
    );
}

#[test]
fn ffi_and_pty_tokens_are_rejected() {
    for (source, reason) in [
        ("fn run(){ CreateProcessW(); }", "forbidden_process_ffi"),
        ("fn run(){ ShellExecuteW(); }", "forbidden_process_ffi"),
        (
            "fn run(){ posix_spawn(); fork(); execve(); }",
            "forbidden_process_ffi",
        ),
        ("fn run(){ openpty(); }", "forbidden_pty_api"),
    ] {
        assert!(error_for("crates/x/src/lib.rs", source).contains(reason));
    }
}

#[test]
fn process_crate_dependencies_are_rejected() {
    for dependency in ["portable-pty", "command-group", "duct", "subprocess"] {
        let manifest =
            format!("[package]\nname='x'\nversion='0.1.0'\n[dependencies]\n{dependency}='1'");
        assert!(
            error_for("crates/x/Cargo.toml", &manifest).contains("forbidden_process_dependency")
        );
    }
}

#[test]
fn unregistered_build_script_constructor_is_rejected() {
    assert!(error_for(
        "crates/x/build.rs",
        "fn main(){std::process::Command::new(\"x\");}"
    )
    .contains("unregistered_callsite"));
}

#[test]
fn cfg_test_constructor_is_excluded() {
    scan_fixture(
        &[FixtureFile::new(
            "crates/x/src/lib.rs",
            "#[cfg(test)] mod tests { fn helper(){std::process::Command::new(\"x\");} }",
        )],
        EMPTY,
    )
    .unwrap();
}

#[test]
fn stale_owner_and_anchor_are_rejected() {
    let allowlist = r#"{"schema_revision":"v0.20.0-m5-process-allowlist-v1","entries":[{"path":"crates/x/src/lib.rs","owner_type":"Wrong","enclosing_function":"Wrong::run","constructor":"std::process::Command","callsite_anchor":"Wrong::run::std::process::Command::new#1","expected_cardinality":1,"boundary_kind":"docker_control","operation_or_control_kind":"docker_closed_operation","contract_revision":"v1","dynamic_test":"focused"}]}"#;
    let error = scan_fixture(
        &[FixtureFile::new(
            "crates/x/src/lib.rs",
            "struct Right; impl Right { fn run(){std::process::Command::new(\"x\");} }",
        )],
        allowlist,
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("allowlist_drift"));
}

#[test]
fn duplicate_unknown_field_and_cardinality_drift_are_rejected() {
    let entry = r#"{"path":"crates/x/src/lib.rs","owner_type":"Root","enclosing_function":"Root::run","constructor":"std::process::Command","callsite_anchor":"Root::run::std::process::Command::new#1","expected_cardinality":2,"boundary_kind":"docker_control","operation_or_control_kind":"docker_closed_operation","contract_revision":"v1","dynamic_test":"focused"}"#;
    let duplicate = format!(
        r#"{{"schema_revision":"v0.20.0-m5-process-allowlist-v1","entries":[{entry},{entry}]}}"#
    );
    assert!(scan_fixture(&[], &duplicate)
        .unwrap_err()
        .to_string()
        .contains("duplicate_allowlist_entry"));
    let unknown =
        r#"{"schema_revision":"v0.20.0-m5-process-allowlist-v1","extra":true,"entries":[]}"#;
    assert!(scan_fixture(&[], unknown)
        .unwrap_err()
        .to_string()
        .contains("allowlist_schema_invalid"));
    let one = "struct Root; impl Root { fn run(){std::process::Command::new(\"x\");} }";
    let allowlist =
        format!(r#"{{"schema_revision":"v0.20.0-m5-process-allowlist-v1","entries":[{entry}]}}"#);
    assert!(
        scan_fixture(&[FixtureFile::new("crates/x/src/lib.rs", one)], &allowlist)
            .unwrap_err()
            .to_string()
            .contains("cardinality_mismatch")
    );
}

#[test]
fn third_constructor_beside_two_registered_calls_is_rejected() {
    let source = "struct Root; impl Root { fn run(){std::process::Command::new(\"a\");std::process::Command::new(\"b\");std::process::Command::new(\"c\");} }";
    let allowlist = r#"{"schema_revision":"v0.20.0-m5-process-allowlist-v1","entries":[{"path":"crates/x/src/lib.rs","owner_type":"Root","enclosing_function":"Root::run","constructor":"std::process::Command","callsite_anchor":"Root::run::std::process::Command::new#1","expected_cardinality":2,"boundary_kind":"docker_control","operation_or_control_kind":"docker_closed_operation","contract_revision":"v1","dynamic_test":"focused"}]}"#;
    assert!(scan_fixture(
        &[FixtureFile::new("crates/x/src/lib.rs", source)],
        allowlist
    )
    .unwrap_err()
    .to_string()
    .contains("cardinality_mismatch"));
}

#[test]
fn historical_route_ids_remain_bound_to_frozen_operation_kinds() {
    let inventory: serde_json::Value = serde_json::from_str(include_str!(
        "../../../scripts/fixtures/v0200-m0-process-inventory.json"
    ))
    .unwrap();
    let actual = inventory["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["production"] == true)
        .map(|entry| {
            (
                entry["id"].as_str().unwrap(),
                entry["target_operation_kind"].as_str().unwrap(),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(actual["native_shell"], "OPAQUE_SHELL");
    assert_eq!(actual["local_skill_executable"], "LOCAL_SKILL_EXECUTABLE");
    assert_eq!(actual["local_plugin_executable"], "LOCAL_PLUGIN_EXECUTABLE");
    assert_eq!(actual["mcp_stdio_session"], "MCP_STDIO_SERVER");
    assert_eq!(
        actual["managed_runtime_version_probe"],
        "MANAGED_RUNTIME_VERSION_PROBE"
    );
    assert_eq!(actual["readonly_git_query"], "READONLY_GIT_QUERY");

    let disposition = include_str!(
        "../../../docs/plans/v0.20.0/2026-09-14-zen-agent-v0.20.0-m5-process-inventory-disposition.md"
    );
    for (route, kind, state) in [
        ("native_shell", "OPAQUE_SHELL", "migrated"),
        (
            "local_skill_executable",
            "LOCAL_SKILL_EXECUTABLE",
            "migrated",
        ),
        (
            "local_plugin_executable",
            "LOCAL_PLUGIN_EXECUTABLE",
            "migrated",
        ),
        ("mcp_stdio_session", "MCP_STDIO_SERVER", "migrated"),
        (
            "managed_runtime_version_probe",
            "MANAGED_RUNTIME_VERSION_PROBE",
            "disabled",
        ),
        ("readonly_git_query", "READONLY_GIT_QUERY", "disabled"),
    ] {
        let row = format!("| `{route}` | `{kind}` | `{state}` |");
        assert!(disposition.contains(&row), "missing disposition row: {row}");
    }
}

#[test]
fn repository_process_sources_match_the_closed_allowlist() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    scan_repository(
        &root,
        &root.join("scripts/fixtures/v0200-m5-process-allowlist.json"),
    )
    .unwrap();
}

#[test]
fn standard_command_import_keeps_standard_spawn_identity() {
    let entry = |constructor: &str, anchor: &str| {
        serde_json::json!({
            "path":"crates/x/src/lib.rs", "owner_type":"Root", "enclosing_function":"Root::run",
            "constructor":constructor, "callsite_anchor":anchor, "expected_cardinality":1,
            "boundary_kind":"fixture", "operation_or_control_kind":"fixture",
            "contract_revision":"v1", "dynamic_test":"standard_command_import_keeps_standard_spawn_identity"
        })
    };
    let allowlist = serde_json::json!({"schema_revision":"v0.20.0-m5-process-allowlist-v1", "entries":[
        entry("std::process::Command", "Root::run::std::process::Command::new#1"),
        entry("std::process::Command::spawn", "Root::run::std::process::Command::spawn#1")
    ]});
    scan_fixture(&[FixtureFile::new("crates/x/src/lib.rs",
        "use std::process::Command; struct Root; impl Root {fn run(){let mut command=Command::new(\"x\"); command.spawn();}}")], &allowlist.to_string()).unwrap();
}

#[test]
fn document_worker_process_calls_match_exact_registered_boundary() {
    const PATH: &str = "bins/zen-agent-document-worker/src/render.rs";
    let mut allowlist: serde_json::Value = serde_json::from_str(include_str!(
        "../../../scripts/fixtures/v0200-m5-process-allowlist.json"
    ))
    .unwrap();
    allowlist["entries"]
        .as_array_mut()
        .unwrap()
        .retain(|entry| entry["path"] == PATH);
    assert_eq!(allowlist["entries"].as_array().unwrap().len(), 2);
    scan_fixture(
        &[FixtureFile::new(
            PATH,
            include_str!("../../../bins/zen-agent-document-worker/src/render.rs"),
        )],
        &allowlist.to_string(),
    )
    .unwrap();
}

#[test]
fn sandbox_init_process_calls_match_exact_registered_boundary() {
    const PATH: &str = "crates/zen-agent-sandbox-protocol/src/init_runtime.rs";
    let mut allowlist: serde_json::Value = serde_json::from_str(include_str!(
        "../../../scripts/fixtures/v0200-m5-process-allowlist.json"
    ))
    .unwrap();
    allowlist["entries"]
        .as_array_mut()
        .unwrap()
        .retain(|entry| entry["path"] == PATH);
    assert_eq!(allowlist["entries"].as_array().unwrap().len(), 2);
    scan_fixture(
        &[FixtureFile::new(
            PATH,
            include_str!("../../zen-agent-sandbox-protocol/src/init_runtime.rs"),
        )],
        &allowlist.to_string(),
    )
    .unwrap();
}

#[test]
fn session_worker_common_process_calls_match_exact_registered_boundary() {
    const PATH: &str = "crates/zen-agent-adapters/src/bin/session_worker.rs";
    let source = include_str!("../src/bin/session_worker.rs");
    // Scope only the common command/environment/process section; the full-repo
    // gate still checks the Linux repository_bundle function and must not be replaced.
    let common = source
        .split_once("fn plain_relative(")
        .expect("common section boundary")
        .0;
    let mut allowlist: serde_json::Value = serde_json::from_str(include_str!(
        "../../../scripts/fixtures/v0200-m5-process-allowlist.json"
    ))
    .unwrap();
    allowlist["entries"]
        .as_array_mut()
        .unwrap()
        .retain(|entry| {
            entry["path"] == PATH
                && matches!(
                    entry["enclosing_function"].as_str(),
                    Some("session_process_command" | "process")
                )
        });
    assert_eq!(allowlist["entries"].as_array().unwrap().len(), 2);
    scan_fixture(&[FixtureFile::new(PATH, common)], &allowlist.to_string()).unwrap();
}

#[test]
fn session_worker_all_process_calls_match_exact_registered_boundary() {
    const PATH: &str = "crates/zen-agent-adapters/src/bin/session_worker.rs";
    let mut allowlist: serde_json::Value = serde_json::from_str(include_str!(
        "../../../scripts/fixtures/v0200-m5-process-allowlist.json"
    ))
    .unwrap();
    allowlist["entries"]
        .as_array_mut()
        .unwrap()
        .retain(|entry| entry["path"] == PATH);
    assert_eq!(allowlist["entries"].as_array().unwrap().len(), 3);
    scan_fixture(
        &[FixtureFile::new(
            PATH,
            include_str!("../src/bin/session_worker.rs"),
        )],
        &allowlist.to_string(),
    )
    .unwrap();
}

#[test]
fn external_test_modules_inherit_exact_parent_cfg() {
    scan_fixture(
        &[
            FixtureFile::new("crates/x/src/lib.rs", "#[cfg(test)] mod tests;"),
            FixtureFile::new(
                "crates/x/src/tests.rs",
                "mod nested; fn helper(){std::process::Command::new(\"x\");}",
            ),
            FixtureFile::new(
                "crates/x/src/tests/nested.rs",
                "fn helper(){std::process::Command::new(\"x\");}",
            ),
        ],
        EMPTY,
    )
    .unwrap();
    scan_fixture(
        &[
            FixtureFile::new(
                "crates/x/src/lib.rs",
                "#[cfg(test)] #[path=\"fixtures.rs\"] mod helpers;",
            ),
            FixtureFile::new(
                "crates/x/src/fixtures.rs",
                "fn helper(){std::process::Command::new(\"x\");}",
            ),
        ],
        EMPTY,
    )
    .unwrap();
}

#[test]
fn test_filename_and_mixed_production_references_never_exempt_processes() {
    let child = "fn helper(){std::process::Command::new(\"x\");}";
    for parent in [
        "mod tests;",
        "#[cfg(test)] mod tests; #[path=\"tests.rs\"] mod production;",
        "#[cfg(test)] mod tests; include!(\"tests.rs\");",
    ] {
        assert!(
            scan_fixture(
                &[
                    FixtureFile::new("crates/x/src/lib.rs", parent),
                    FixtureFile::new("crates/x/src/tests.rs", child),
                ],
                EMPTY
            )
            .is_err(),
            "{parent}"
        );
    }
    assert!(scan_fixture(&[FixtureFile::new("crates/x/src/tests.rs", child)], EMPTY).is_err());
}

#[test]
fn production_cfg_predicates_containing_test_are_not_excluded() {
    for cfg in ["not(test)", "any(test, unix)", "feature=\"test-fixtures\""] {
        let source = format!(
            "#[cfg({cfg})] mod production {{fn run(){{std::process::Command::new(\"x\");}}}}"
        );
        assert!(
            scan_fixture(&[FixtureFile::new("crates/x/src/lib.rs", source)], EMPTY).is_err(),
            "{cfg}"
        );
    }
}

#[test]
fn file_level_test_cfg_excludes_only_test_enabled_source() {
    scan_fixture(
        &[FixtureFile::new(
            "crates/x/src/fixtures.rs",
            "#![cfg(test)] fn run(){std::process::Command::new(\"x\");}",
        )],
        EMPTY,
    )
    .unwrap();
    assert!(scan_fixture(
        &[FixtureFile::new(
            "crates/x/src/lib.rs",
            "#![cfg(not(test))] fn run(){std::process::Command::new(\"x\");}"
        )],
        EMPTY
    )
    .is_err());
}

#[test]
fn conditional_path_and_manifest_include_keep_production_reference_visible() {
    for parent in [
        "#[cfg(test)] mod tests; #[cfg_attr(feature=\"alias\",path=\"tests.rs\")] mod production;",
        "#[cfg(test)] mod tests; include!(concat!(env!(\"CARGO_MANIFEST_DIR\"),\"/src/tests.rs\"));",
    ] {
        assert!(scan_fixture(&[
            FixtureFile::new("crates/x/src/lib.rs", parent),
            FixtureFile::new("crates/x/src/tests.rs", "fn run(){std::process::Command::new(\"x\");}"),
        ], EMPTY).is_err(), "{parent}");
    }
}

#[test]
fn external_paths_cannot_claim_a_repository_file_as_test_only() {
    for path in [
        "/crates/x/src/tests.rs",
        "../../../../../crates/x/src/tests.rs",
    ] {
        let parent = format!("#[cfg(test)] #[path=\"{path}\"] mod tests;");
        assert!(scan_fixture(
            &[
                FixtureFile::new("crates/x/src/lib.rs", parent),
                FixtureFile::new(
                    "crates/x/src/tests.rs",
                    "fn run(){std::process::Command::new(\"x\");}"
                ),
            ],
            EMPTY
        )
        .is_err());
    }
}

#[test]
fn nested_inline_and_conjunctive_test_cfg_are_resolved() {
    scan_fixture(
        &[
            FixtureFile::new(
                "crates/x/src/lib.rs",
                "mod services { #[cfg(all(test,unix))] mod fixtures; }",
            ),
            FixtureFile::new(
                "crates/x/src/services/fixtures.rs",
                "fn run(){std::process::Command::new(\"x\");}",
            ),
        ],
        EMPTY,
    )
    .unwrap();
}

#[test]
fn explicit_path_does_not_exempt_default_directory_lookalikes() {
    assert!(
        scan_fixture(
            &[
                FixtureFile::new(
                    "crates/x/src/service.rs",
                    "#[cfg(test)] #[path=\"fixtures.rs\"] mod tests;"
                ),
                FixtureFile::new(
                    "crates/x/src/fixtures.rs",
                    "fn test_only(){std::process::Command::new(\"x\");}"
                ),
                FixtureFile::new(
                    "crates/x/src/service/fixtures.rs",
                    "fn production(){std::process::Command::new(\"x\");}"
                ),
            ],
            EMPTY
        )
        .is_err(),
        "only the explicit relative path may be exempted"
    );
}

#[test]
fn unresolved_module_paths_fail_closed() {
    assert!(scan_fixture(
        &[
            FixtureFile::new(
                "crates/x/src/lib.rs",
                "#[cfg(test)] mod tests; #[path=concat!(\"tests\",\".rs\")] mod production;"
            ),
            FixtureFile::new(
                "crates/x/src/tests.rs",
                "fn run(){std::process::Command::new(\"x\");}"
            ),
        ],
        EMPTY
    )
    .unwrap_err()
    .to_string()
    .contains("unresolved_module_source"));
}

#[test]
fn unresolved_absolute_module_sources_fail_closed_even_without_local_child() {
    assert!(scan_fixture(
        &[FixtureFile::new(
            "crates/x/src/lib.rs",
            "#[path=\"/external/shared.rs\"] mod production;"
        )],
        EMPTY
    )
    .unwrap_err()
    .to_string()
    .contains("unresolved_module_source"));
}
