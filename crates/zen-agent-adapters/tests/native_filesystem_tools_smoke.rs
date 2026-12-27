use anyhow::Result;
use zen_agent_adapters::NativeToolExecutor;
use zen_agent_domain::{SandboxProfile, ToolBackend};
use zen_agent_ports::{ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort};

#[test]
fn v0220_nested_environment_paths_are_sensitive() {
    for path in [
        "config/.env",
        "config/.env.local",
        "CONFIG/.ENV",
        "config\\.env",
        ".ssh",
        "config/.env/data.txt",
    ] {
        let decision = zen_agent_adapters::classify_workspace_path_for_test(path);
        assert_eq!(decision.state, "blocked", "{path}");
        assert_eq!(decision.reason_code, "readiness.path.sensitive_path");
    }
    assert_eq!(
        zen_agent_adapters::classify_workspace_path_for_test("config/.editorconfig").state,
        "ready"
    );
}

#[test]
fn native_path_classifier_blocks_sensitive_paths() {
    let classified = zen_agent_adapters::classify_workspace_path_for_test(".env");
    assert_eq!(classified.state, "blocked");
    assert_eq!(classified.reason_code, "readiness.path.sensitive_path");

    let classified = zen_agent_adapters::classify_workspace_path_for_test(".ssh/id_rsa");
    assert_eq!(classified.state, "blocked");
    assert_eq!(classified.reason_code, "readiness.path.sensitive_path");
}

#[test]
fn native_path_classifier_reports_workspace_boundary_and_invalid_glob() {
    assert_eq!(
        zen_agent_adapters::classify_workspace_path_for_test("../outside").reason_code,
        "readiness.path.workspace_boundary"
    );
    assert_eq!(
        zen_agent_adapters::classify_glob_pattern_for_test("../*.rs").reason_code,
        "readiness.path.invalid_glob"
    );
}

fn assert_bounded_output(output: &serde_json::Value, expected_rule: &str) {
    assert_eq!(output["max_result_bytes"], 64 * 1024);
    assert_eq!(output["summary_rule"], expected_rule);
    assert!(output["original_bytes"].as_u64().expect("original bytes") > 0);
    assert!(output["returned_bytes"].as_u64().expect("returned bytes") > 0);
    assert!(output["returned_bytes"].as_u64().unwrap() <= 64 * 1024);
    assert!(output["truncation_reason"].is_string());
}

#[tokio::test]
async fn native_fs_list_rejects_missing_filesystem_read_capability() -> Result<()> {
    let workspace = unique_workspace("fs-list-cap")?;
    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.list".to_owned(),
            input_json: serde_json::json!({ "path": "." }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::no_external_access()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("missing read capability should fail");

    assert!(error.to_string().contains("missing FilesystemRead"));
    Ok(())
}

#[tokio::test]
async fn native_fs_list_rejects_workspace_escape_paths() -> Result<()> {
    let workspace = unique_workspace("fs-list-boundary")?;
    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.list".to_owned(),
            input_json: serde_json::json!({ "path": "../outside" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("escape should fail");

    assert!(error.to_string().contains("workspace boundary"));
    Ok(())
}

#[tokio::test]
async fn native_fs_list_returns_workspace_relative_entries() -> Result<()> {
    let workspace = unique_workspace("fs-list")?;
    std::fs::create_dir_all(workspace.join("src"))?;
    std::fs::write(workspace.join("README.md"), "hello")?;
    std::fs::write(workspace.join("src").join("main.rs"), "fn main() {}")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.list".to_owned(),
            input_json: serde_json::json!({
                "path": ".",
                "max_depth": 1,
                "limit": 10
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["normalized_path"], ".");
    assert_eq!(output["original_count"], 2);
    assert_eq!(output["returned_count"], 2);
    assert_eq!(output["truncated"], false);
    let paths = output["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .map(|entry| entry["path"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(paths, vec!["README.md", "src"]);
    Ok(())
}

#[tokio::test]
async fn native_fs_list_ignores_default_ignored_directories() -> Result<()> {
    let workspace = unique_workspace("fs-list-ignore")?;
    std::fs::create_dir_all(workspace.join(".git"))?;
    std::fs::create_dir_all(workspace.join("target"))?;
    std::fs::write(workspace.join("visible.txt"), "ok")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.list".to_owned(),
            input_json: serde_json::json!({ "path": ".", "max_depth": 2 }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert!(output["ignored_directories"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == ".git"));
    let rendered = output["entries"].to_string();
    assert!(!rendered.contains(".git"));
    assert!(!rendered.contains("target"));
    assert!(rendered.contains("visible.txt"));
    Ok(())
}

#[tokio::test]
async fn native_fs_list_truncates_to_limit_deterministically() -> Result<()> {
    let workspace = unique_workspace("fs-list-limit")?;
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(workspace.join(name), name)?;
    }

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.list".to_owned(),
            input_json: serde_json::json!({ "path": ".", "limit": 2 }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    // Scanning stops at the result limit; the count covers only the observed prefix.
    assert_eq!(output["original_count"], 2);
    assert_eq!(output["count_is_exact"], false);
    assert_eq!(output["scan_complete"], false);
    assert_eq!(output["returned_count"], 2);
    assert_eq!(output["truncated"], true);
    let paths = output["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["path"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(paths, vec!["a.txt", "b.txt"]);
    Ok(())
}

#[tokio::test]
async fn native_fs_list_reports_large_output_boundary_fields() -> Result<()> {
    let workspace = unique_workspace("fs-list-boundary-fields")?;
    std::fs::write(workspace.join("a.txt"), "a")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.list".to_owned(),
            input_json: serde_json::json!({ "path": "." }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_bounded_output(&output, "filesystem_listing_summary");
    assert_eq!(output["truncation_reason"], "none");
    Ok(())
}

#[tokio::test]
async fn native_fs_glob_returns_workspace_relative_matches() -> Result<()> {
    let workspace = unique_workspace("fs-glob")?;
    std::fs::create_dir_all(workspace.join("src/bin"))?;
    std::fs::write(workspace.join("src/lib.rs"), "lib")?;
    std::fs::write(workspace.join("src/bin/main.rs"), "main")?;
    std::fs::write(workspace.join("README.md"), "readme")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.glob".to_owned(),
            input_json: serde_json::json!({ "pattern": "**/*.rs", "path": "." }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    let paths = output["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["path"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(paths, vec!["src/bin/main.rs", "src/lib.rs"]);
    assert_eq!(output["truncated"], false);
    Ok(())
}

#[tokio::test]
async fn native_fs_glob_rejects_invalid_patterns() -> Result<()> {
    let workspace = unique_workspace("fs-glob-invalid")?;
    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.glob".to_owned(),
            input_json: serde_json::json!({ "pattern": "../*.rs" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("parent traversal pattern should fail");

    assert!(error.to_string().contains("invalid glob pattern"));
    Ok(())
}

#[tokio::test]
async fn native_fs_glob_ignores_default_ignored_directories() -> Result<()> {
    let workspace = unique_workspace("fs-glob-ignore")?;
    std::fs::create_dir_all(workspace.join("target"))?;
    std::fs::write(workspace.join("target/generated.rs"), "ignored")?;
    std::fs::write(workspace.join("main.rs"), "visible")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.glob".to_owned(),
            input_json: serde_json::json!({ "pattern": "**/*.rs" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert!(output["matches"].to_string().contains("main.rs"));
    assert!(!output["matches"].to_string().contains("generated.rs"));
    assert!(output["ignored_directories"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "target"));
    Ok(())
}

#[tokio::test]
async fn native_fs_glob_omits_opaque_shell_snapshot_copies() -> Result<()> {
    let workspace = unique_workspace("fs-glob-opaque-shell")?;
    let snapshot = workspace.join(".zen-agent/opaque-shell-run/run-1");
    std::fs::create_dir_all(&snapshot)?;
    std::fs::write(workspace.join("guess_number.py"), "print('source')")?;
    std::fs::write(snapshot.join("guess_number.py"), "print('copy')")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.glob".to_owned(),
            input_json: serde_json::json!({ "pattern": "**/guess_number.py" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["original_count"], 1);
    assert_eq!(output["matches"][0]["path"], "guess_number.py");
    assert_eq!(
        output["ignored_directories"][0],
        ".zen-agent/opaque-shell-run"
    );
    Ok(())
}

#[tokio::test]
async fn native_fs_glob_truncates_to_limit_deterministically() -> Result<()> {
    let workspace = unique_workspace("fs-glob-limit")?;
    for name in ["a.rs", "b.rs", "c.rs"] {
        std::fs::write(workspace.join(name), name)?;
    }

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.glob".to_owned(),
            input_json: serde_json::json!({ "pattern": "*.rs", "limit": 2 }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    // Scanning stops at the result limit; the count covers only the observed prefix.
    assert_eq!(output["original_count"], 2);
    assert_eq!(output["count_is_exact"], false);
    assert_eq!(output["scan_complete"], false);
    assert_eq!(output["returned_count"], 2);
    assert_eq!(output["truncated"], true);
    let paths = output["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["path"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(paths, vec!["a.rs", "b.rs"]);
    Ok(())
}

#[tokio::test]
async fn native_fs_glob_reports_large_output_boundary_fields() -> Result<()> {
    let workspace = unique_workspace("fs-glob-boundary-fields")?;
    std::fs::write(workspace.join("a.rs"), "a")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.glob".to_owned(),
            input_json: serde_json::json!({ "pattern": "*.rs" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_bounded_output(&output, "filesystem_glob_summary");
    assert_eq!(output["truncation_reason"], "none");
    Ok(())
}

#[tokio::test]
async fn native_fs_grep_rejects_missing_filesystem_read_capability() -> Result<()> {
    let workspace = unique_workspace("fs-grep-cap")?;
    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.grep".to_owned(),
            input_json: serde_json::json!({ "query": "needle", "path": "." }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::no_external_access()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("missing read capability should fail");

    assert!(error.to_string().contains("missing FilesystemRead"));
    Ok(())
}

#[tokio::test]
async fn native_fs_grep_rejects_workspace_escape_paths() -> Result<()> {
    let workspace = unique_workspace("fs-grep-boundary")?;
    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.grep".to_owned(),
            input_json: serde_json::json!({ "query": "needle", "path": "../outside" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("escape should fail");

    assert!(error.to_string().contains("workspace boundary"));
    Ok(())
}

#[tokio::test]
async fn native_fs_grep_rejects_empty_query() -> Result<()> {
    let workspace = unique_workspace("fs-grep-empty")?;
    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.grep".to_owned(),
            input_json: serde_json::json!({ "query": "   ", "path": "." }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("empty query should fail");

    assert!(error.to_string().contains("query is required"));
    Ok(())
}

#[tokio::test]
async fn native_fs_grep_rejects_invalid_include_pattern() -> Result<()> {
    let workspace = unique_workspace("fs-grep-invalid-include")?;
    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.grep".to_owned(),
            input_json: serde_json::json!({ "query": "needle", "include": "../*.rs" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("parent traversal include should fail");

    assert!(error.to_string().contains("invalid glob pattern"));
    Ok(())
}

#[tokio::test]
async fn native_fs_grep_returns_workspace_relative_line_matches() -> Result<()> {
    let workspace = unique_workspace("fs-grep")?;
    std::fs::create_dir_all(workspace.join("src"))?;
    std::fs::write(
        workspace.join("src").join("lib.rs"),
        "alpha\nneedle one\nbeta\nneedle two\n",
    )?;
    std::fs::write(workspace.join("README.md"), "needle docs\n")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.grep".to_owned(),
            input_json: serde_json::json!({
                "query": "needle",
                "path": ".",
                "include": "**/*.rs",
                "context_lines": 1,
                "limit": 10
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["normalized_path"], ".");
    assert_eq!(output["searched_file_count"], 1);
    assert_eq!(output["original_count"], 2);
    assert_eq!(output["returned_count"], 2);
    assert_eq!(output["truncated"], false);
    let matches = output["matches"].as_array().expect("matches");
    assert_eq!(matches[0]["path"], "src/lib.rs");
    assert_eq!(matches[0]["line_number"], 2);
    assert_eq!(matches[0]["line"], "needle one");
    assert_eq!(matches[0]["before"], serde_json::json!(["alpha"]));
    assert_eq!(matches[0]["after"], serde_json::json!(["beta"]));
    assert_eq!(matches[1]["line_number"], 4);
    Ok(())
}

#[tokio::test]
async fn native_fs_grep_supports_case_insensitive_literal_search() -> Result<()> {
    let workspace = unique_workspace("fs-grep-case")?;
    std::fs::write(workspace.join("main.rs"), "Needle\nneedle\n")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.grep".to_owned(),
            input_json: serde_json::json!({
                "query": "needle",
                "case_sensitive": false,
                "include": "*.rs"
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["original_count"], 2);
    assert_eq!(output["returned_count"], 2);
    Ok(())
}

#[tokio::test]
async fn native_fs_grep_ignores_default_ignored_directories() -> Result<()> {
    let workspace = unique_workspace("fs-grep-ignore")?;
    std::fs::create_dir_all(workspace.join("target"))?;
    std::fs::write(
        workspace.join("target").join("generated.rs"),
        "needle ignored\n",
    )?;
    std::fs::write(workspace.join("main.rs"), "needle visible\n")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.grep".to_owned(),
            input_json: serde_json::json!({ "query": "needle", "include": "**/*.rs" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert!(output["matches"].to_string().contains("main.rs"));
    assert!(!output["matches"].to_string().contains("generated.rs"));
    assert!(output["ignored_directories"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "target"));
    Ok(())
}

#[tokio::test]
async fn native_fs_grep_skips_binary_and_large_files() -> Result<()> {
    let workspace = unique_workspace("fs-grep-skip")?;
    std::fs::write(workspace.join("ok.rs"), "needle visible\n")?;
    std::fs::write(workspace.join("binary.rs"), vec![0, 159, 146, 150])?;
    std::fs::write(workspace.join("large.rs"), "needle\n".repeat(5000))?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.grep".to_owned(),
            input_json: serde_json::json!({
                "query": "needle",
                "include": "*.rs",
                "max_file_bytes": 1024
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["searched_file_count"], 1);
    assert_eq!(output["skipped_binary_count"], 1);
    assert_eq!(output["skipped_large_file_count"], 1);
    assert_eq!(output["original_count"], 1);
    Ok(())
}

#[tokio::test]
async fn native_fs_grep_truncates_to_limit_deterministically() -> Result<()> {
    let workspace = unique_workspace("fs-grep-limit")?;
    std::fs::write(workspace.join("main.rs"), "needle a\nneedle b\nneedle c\n")?;

    let first = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.grep".to_owned(),
            input_json: serde_json::json!({
                "query": "needle",
                "include": "*.rs",
                "limit": 2
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;
    let second = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.grep".to_owned(),
            input_json: serde_json::json!({
                "query": "needle",
                "include": "*.rs",
                "limit": 2
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    assert_eq!(first.output_json, second.output_json);
    let output: serde_json::Value = serde_json::from_str(&first.output_json)?;
    assert_bounded_output(&output, "filesystem_grep_summary");
    // Scanning stops at the result limit; the count covers only the observed prefix.
    assert_eq!(output["original_count"], 2);
    assert_eq!(output["count_is_exact"], false);
    assert_eq!(output["scan_complete"], false);
    assert_eq!(output["returned_count"], 2);
    assert_eq!(output["truncated"], true);
    assert_eq!(output["truncation_reason"], "limit");
    Ok(())
}

#[tokio::test]
async fn native_fs_grep_truncates_to_max_result_bytes_deterministically() -> Result<()> {
    let workspace = unique_workspace("fs-grep-max-bytes")?;
    let mut content = String::new();
    for index in 0..2000 {
        content.push_str(&format!("needle line {index:04} {}\n", "x".repeat(80)));
    }
    std::fs::write(workspace.join("main.rs"), content)?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.grep".to_owned(),
            input_json: serde_json::json!({
                "query": "needle",
                "include": "*.rs",
                "limit": 1000,
                "max_file_bytes": 262144
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_bounded_output(&output, "filesystem_grep_summary");
    assert_eq!(output["truncated"], true);
    assert!(["max_result_bytes", "limit_and_max_result_bytes"]
        .contains(&output["truncation_reason"].as_str().unwrap()));
    assert!(
        output["returned_count"].as_u64().unwrap() < output["original_count"].as_u64().unwrap()
    );
    Ok(())
}

fn unique_workspace(label: &str) -> Result<std::path::PathBuf> {
    let root = std::env::temp_dir().join(format!("zen-agent-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    Ok(root)
}

fn test_context_with_root(
    workspace_root: &std::path::Path,
    sandbox_profile: SandboxProfile,
) -> ToolExecutionContext {
    ToolExecutionContext {
        authorization_root: workspace_root.to_path_buf(),
        working_directory: workspace_root.to_path_buf(),
        sandbox_profile,
        ..ToolExecutionContext::test_default()
    }
}
