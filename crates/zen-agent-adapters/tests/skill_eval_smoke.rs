use anyhow::Result;
use std::path::{Path, PathBuf};
use zen_agent_adapters::skill_eval::evaluate_skill_package_offline;
use zen_agent_adapters::FilesystemSkillCatalog;
use zen_agent_domain::{SkillEvalMode, SKILL_EVAL_SCHEMA_VERSION};
use zen_agent_ports::ExtensionCatalogPort;

const INPUT_SCHEMA: &str = r#"{
  "type": "object",
  "properties": { "topic": { "type": "string" } },
  "required": ["topic"],
  "additionalProperties": false
}"#;

const OUTPUT_SCHEMA: &str = r#"{
  "type": "object",
  "properties": {
    "status": { "type": "string" },
    "unchecked": { "type": "array", "items": { "type": "string" } }
  },
  "required": ["status"],
  "additionalProperties": false
}"#;

fn write_package(
    skills_root: &Path,
    dir_name: &str,
    skill_name: &str,
    examples: &str,
    input_schema: &str,
    output_schema: &str,
) -> Result<PathBuf> {
    let dir = skills_root.join(dir_name);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join("SKILL.md"),
        format!(
            "---\nname: {skill_name}\ndescription: Sample eval fixture skill.\nversion: 1.0.0\ncategory: workflow\n---\nReturn strict JSON.\n"
        ),
    )?;
    std::fs::write(dir.join("input.schema.json"), input_schema)?;
    std::fs::write(dir.join("output.schema.json"), output_schema)?;
    std::fs::write(dir.join("examples.json"), examples)?;
    Ok(dir)
}

#[tokio::test]
async fn offline_contract_eval_passes_valid_package_with_schemas_and_examples() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let skills_root = temp.path().join("skills");
    let array_examples = r#"[
        {
            "name": "case_1",
            "input": { "topic": "alpha" },
            "output": { "status": "reviewed", "unchecked": ["lip_sync"] },
            "assertions": [
                { "kind": "equals", "pointer": "/status", "expected": "reviewed" },
                { "kind": "contains", "pointer": "/unchecked", "expected": "lip_sync" }
            ]
        },
        {
            "name": "case_2",
            "input": { "topic": "beta" },
            "output": { "status": "reviewed" }
        }
    ]"#;
    let wrapped_examples = r#"{
        "cases": [
            {
                "name": "case_1",
                "input": { "topic": "alpha" },
                "output": { "status": "reviewed", "unchecked": ["lip_sync"] }
            },
            {
                "name": "case_2",
                "input": { "topic": "beta" },
                "output": { "status": "reviewed" }
            }
        ]
    }"#;

    for (dir_name, name, examples) in [
        ("sample-array", "skill.sample-array", array_examples),
        ("sample-wrapped", "skill.sample-wrapped", wrapped_examples),
    ] {
        let package_dir = write_package(
            &skills_root,
            dir_name,
            name,
            examples,
            INPUT_SCHEMA,
            OUTPUT_SCHEMA,
        )?;
        let catalog = FilesystemSkillCatalog::new(
            skills_root.clone(),
            temp.path().join("no-workspace-skills"),
        );
        let descriptor = catalog.get_skill_package(name).await?.expect("package");
        let report = evaluate_skill_package_offline(&package_dir, None, None, None).await?;
        assert_eq!(report.schema_version, SKILL_EVAL_SCHEMA_VERSION);
        assert_eq!(report.mode, SkillEvalMode::ContractOnly);
        assert_eq!(report.summary.total_cases, 2);
        assert_eq!(report.summary.passed_cases, 2);
        assert_eq!(report.summary.failed_cases, 0);
        assert_eq!(report.summary.pass_rate_bps, 10_000);
        assert!(report.baseline_diff.is_none());
        assert!(report.skill.manifest_sha256.is_some());
        assert_eq!(
            report.skill.manifest_sha256,
            descriptor.source.manifest_sha256
        );
    }
    Ok(())
}

#[tokio::test]
async fn offline_eval_fails_on_schema_violation_and_remote_ref_is_blocked() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let skills_root = temp.path().join("skills");
    let bad_examples = r#"[{"name":"case_1","input":{"topic":"alpha"},"output":{"status":{"secret":"sk-live-secret-value"}}}]"#;
    let package_dir = write_package(
        &skills_root,
        "bad-output",
        "skill.bad-output",
        bad_examples,
        INPUT_SCHEMA,
        OUTPUT_SCHEMA,
    )?;
    let report = evaluate_skill_package_offline(&package_dir, None, None, None).await?;
    assert_eq!(report.summary.total_cases, 1);
    assert_eq!(report.summary.failed_cases, 1);
    let case = &report.cases[0];
    assert!(!case.output_schema_valid);
    assert!(!case.passed);
    assert!(!case.failure_reasons.is_empty());
    let serialized = serde_json::to_string(&report)?;
    assert!(serialized.contains("[REDACTED]"), "{serialized}");
    assert!(!serialized.contains("sk-live-secret-value"), "{serialized}");

    let remote_schema = r#"{
        "type": "object",
        "properties": { "status": { "$ref": "https://example.invalid/evil.json" } }
    }"#;
    let remote_dir = write_package(
        &skills_root,
        "remote-ref",
        "skill.remote-ref",
        r#"[{"name":"case_1","input":{"topic":"alpha"},"output":{"status":"reviewed"}}]"#,
        INPUT_SCHEMA,
        remote_schema,
    )?;
    let error = evaluate_skill_package_offline(&remote_dir, None, None, None)
        .await
        .expect_err("remote ref must fail closed");
    assert_eq!(error.code, "skill.eval.remote_ref_denied");

    let recursive_schema = r#"{
        "type": "object",
        "properties": { "status": { "$recursiveRef": "https://example.invalid/evil.json" } }
    }"#;
    let recursive_dir = write_package(
        &skills_root,
        "recursive-ref",
        "skill.recursive-ref",
        r#"[{"name":"case_1","input":{"topic":"alpha"},"output":{"status":"reviewed"}}]"#,
        INPUT_SCHEMA,
        recursive_schema,
    )?;
    let error = evaluate_skill_package_offline(&recursive_dir, None, None, None)
        .await
        .expect_err("recursive ref must fail closed");
    assert_eq!(error.code, "skill.eval.remote_ref_denied");

    let nested_remote_schema = r#"{
        "type": "object",
        "properties": { "const": { "$ref": "https://example.invalid/evil.json" } }
    }"#;
    let nested_dir = write_package(
        &skills_root,
        "nested-remote-ref",
        "skill.nested-remote-ref",
        r#"[{"name":"case_1","input":{"topic":"alpha"},"output":{"const":"value"}}]"#,
        INPUT_SCHEMA,
        nested_remote_schema,
    )?;
    let error = evaluate_skill_package_offline(&nested_dir, None, None, None)
        .await
        .expect_err("nested remote ref must fail closed");
    assert_eq!(error.code, "skill.eval.remote_ref_denied");
    Ok(())
}

#[tokio::test]
async fn offline_predictions_mode_scores_external_outputs_and_redacts_secrets() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let skills_root = temp.path().join("skills");
    let examples = r#"[
        {
            "name": "case_1",
            "input": { "topic": "alpha" },
            "output": { "status": "reviewed" },
            "assertions": [
                { "kind": "equals", "pointer": "/status", "expected": "sk-secret-dataset-token" },
                {
                    "kind": "contains",
                    "pointer": "/note",
                    "expected": "https://bucket.oss-cn-beijing.aliyuncs.com/shot.mp4?OSSAccessKeyId=LTAI5tSecret&Signature=abc%2Fdef%3D&x-oss-process=video"
                }
            ]
        },
        {
            "name": "case_2",
            "input": { "topic": "beta" },
            "output": { "status": "reviewed" },
            "assertions": [
                { "kind": "not_equals", "pointer": "/status", "forbidden": "sk-secret-forbidden" }
            ]
        }
    ]"#;
    let package_dir = write_package(
        &skills_root,
        "prediction-skill",
        "skill.prediction",
        examples,
        INPUT_SCHEMA,
        OUTPUT_SCHEMA,
    )?;
    let predictions_path = temp.path().join("predictions.json");
    std::fs::write(
        &predictions_path,
        r#"[
            {
                "name": "case_1",
                "output": {
                    "status": "sk-secret-prediction-output",
                    "note": "https://bucket.oss-cn-beijing.aliyuncs.com/shot.mp4?OSSAccessKeyId=LTAI5tSecret&Signature=abc%2Fdef%3D"
                },
                "latency_ms": 12,
                "total_tokens": 34
            },
            {
                "name": "case_2",
                "output": { "status": "reviewed" },
                "latency_ms": 8,
                "total_tokens": 16
            }
        ]"#,
    )?;

    let report =
        evaluate_skill_package_offline(&package_dir, None, Some(&predictions_path), None).await?;
    assert_eq!(report.mode, SkillEvalMode::Predictions);
    assert_eq!(report.summary.total_cases, 2);
    assert_eq!(report.summary.passed_cases, 1);
    assert_eq!(report.summary.failed_cases, 1);
    assert_eq!(report.summary.total_tokens, 50);
    assert_eq!(report.summary.total_latency_ms, 20);
    let serialized = serde_json::to_string(&report)?;
    assert!(serialized.contains("[REDACTED]"), "{serialized}");
    assert!(!serialized.contains("sk-secret"));
    assert!(!serialized.contains("LTAI5tSecret"));
    assert!(!serialized.contains("abc%2Fdef%3D"));
    assert!(!serialized.contains("prediction-output"));

    let map_predictions_path = temp.path().join("map-predictions.json");
    std::fs::write(
        &map_predictions_path,
        r#"{"case_1":{"status":"reviewed"},"case_2":{"status":"reviewed"}}"#,
    )?;
    let map_report =
        evaluate_skill_package_offline(&package_dir, None, Some(&map_predictions_path), None)
            .await?;
    assert_eq!(map_report.summary.total_cases, 2);
    assert_eq!(map_report.summary.passed_cases, 1);

    let missing_predictions_path = temp.path().join("missing-prediction.json");
    std::fs::write(
        &missing_predictions_path,
        r#"[{"name":"case_1","output":{"status":"reviewed"}}]"#,
    )?;
    let missing_report = evaluate_skill_package_offline(
        &package_dir,
        None,
        Some(&missing_predictions_path),
        None,
    )
    .await?;
    assert_eq!(missing_report.summary.assertion_passed_cases, 0);
    let missing_case = missing_report
        .cases
        .iter()
        .find(|case| case.name == "case_2")
        .expect("case_2");
    assert!(!missing_case.passed);
    assert!(missing_case.input_schema_valid);
    assert!(missing_case
        .failure_reasons
        .iter()
        .any(|reason| reason.contains("prediction missing")));
    Ok(())
}

#[tokio::test]
async fn offline_eval_rejects_symlinked_dataset_file() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let skills_root = temp.path().join("skills");
    let package_dir = write_package(
        &skills_root,
        "symlink-dataset",
        "skill.symlink-dataset",
        r#"[{"name":"case_1","input":{"topic":"alpha"},"output":{"status":"reviewed"}}]"#,
        INPUT_SCHEMA,
        OUTPUT_SCHEMA,
    )?;
    let outside = temp.path().join("outside-dataset.json");
    std::fs::write(
        &outside,
        r#"[{"name":"case_1","input":{"topic":"alpha"},"output":{"status":"reviewed"}}]"#,
    )?;
    let link = temp.path().join("dataset-link.json");
    if let Err(error) = create_file_symlink(&outside, &link) {
        if cfg!(windows) && error.raw_os_error() == Some(1314) {
            eprintln!("dataset symlink test unavailable: Windows symlink privilege required");
            return Ok(());
        }
        return Err(error.into());
    }
    let error = evaluate_skill_package_offline(&package_dir, Some(&link), None, None)
        .await
        .expect_err("symlinked dataset must be rejected");
    assert_eq!(error.code, "skill.eval.invalid_dataset");
    Ok(())
}

fn create_file_symlink(original: &Path, link: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(original, link)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(original, link)
    }
}

#[tokio::test]
async fn offline_eval_rejects_blocked_skill_package_with_missing_required_reference() -> Result<()>
{
    let temp = tempfile::tempdir()?;
    let package_dir = temp.path().join("skills").join("blocked-skill");
    std::fs::create_dir_all(&package_dir)?;
    std::fs::write(
        package_dir.join("SKILL.md"),
        "---\nname: skill.blocked\ndescription: Blocked fixture.\nversion: 1.0.0\ncategory: workflow\nrequired_references:\n  - references/missing.md\n---\nBody.\n",
    )?;
    let error = evaluate_skill_package_offline(&package_dir, None, None, None)
        .await
        .expect_err("blocked package must be rejected");
    assert_eq!(error.code, "skill.eval.package_blocked");
    Ok(())
}

#[tokio::test]
async fn baseline_requires_same_skill_mode_and_common_case_content() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let cases = r#"[{"name":"a","input":{"topic":"alpha"}},{"name":"b","input":{"topic":"b"}}]"#;
    let package = write_package(temp.path(), "demo", "demo", cases, INPUT_SCHEMA, OUTPUT_SCHEMA)?;
    let base = evaluate_skill_package_offline(&package, None, None, None).await?;
    let path = temp.path().join("base.json");
    let json = serde_json::to_value(&base)?;
    for (pointer, replacement) in [
        ("/skill/name", "other"),
        ("/mode", "predictions"),
    ] {
        let mut altered = json.clone();
        *altered.pointer_mut(pointer).unwrap() = replacement.into();
        std::fs::write(&path, serde_json::to_vec(&altered)?)?;
        let err = evaluate_skill_package_offline(&package, None, None, Some(&path))
            .await
            .unwrap_err();
        assert_eq!(err.code, "skill.eval.invalid_baseline");
    }
    let mut legacy = json.clone();
    let fields = legacy.as_object_mut().unwrap();
    fields.remove("dataset_sha256");
    fields.remove("case_sha256");
    std::fs::write(&path, serde_json::to_vec(&legacy)?)?;
    let err = evaluate_skill_package_offline(&package, None, None, Some(&path))
        .await
        .unwrap_err();
    assert_eq!(err.code, "skill.eval.invalid_baseline");
    assert!(err.message.contains("Regenerate"));

    std::fs::write(&path, serde_json::to_vec(&base)?)?;
    let dataset = temp.path().join("dataset.json");
    std::fs::write(&dataset, cases.replace("alpha", "changed"))?;
    let err = evaluate_skill_package_offline(&package, Some(&dataset), None, Some(&path))
        .await
        .unwrap_err();
    assert_eq!(err.code, "skill.eval.invalid_baseline");
    std::fs::write(&dataset, cases.replace(r#""name":"b""#, r#""name":"c""#))?;
    let report = evaluate_skill_package_offline(&package, Some(&dataset), None, Some(&path)).await?;
    let value = serde_json::to_value(report)?;
    assert_eq!(value["baseline_diff"]["missing_cases"][0], "b");
    assert_eq!(value["baseline_diff"]["added_cases"][0], "c");
    assert_ne!(value["dataset_sha256"], json["dataset_sha256"]);
    Ok(())
}
