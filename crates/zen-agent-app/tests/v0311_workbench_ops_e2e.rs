//! v0.31.1 Task 10: output artifact slice helper and execpolicy inspection summary
//! through the public `ZenAgentApp` surface.

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use zen_agent_adapters::{
    load_execpolicy, InMemoryProtectedSecretBackend, LocalProgramOutputArtifactStore,
    ProtectedProgramSecretResolver, SqliteRuntimeStateStore, StubChatModel,
};
use zen_agent_app::{RuntimeBuilder, SandboxRuntimeBootstrapConfig, ZenAgentApp};
use zen_agent_core::{ApprovalProfileConfig, SandboxProfileConfig};
use zen_agent_domain::{ApprovalTtlPolicy, ProgramOutputStream};
use zen_agent_ports::{ProgramOutputArtifactPort, StoreProgramOutputCommand};

async fn build_app(root: &Path, setup: impl FnOnce(&Path)) -> Result<ZenAgentApp> {
    let workspace = root.join("workspace");
    let profile = root.join("profile");
    let db_path = root.join("db/runtime.sqlite3");
    std::fs::create_dir_all(&workspace)?;
    std::fs::create_dir_all(&profile)?;
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    setup(&profile);
    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(&db_path, ttl).await?;
    let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let resolver = Arc::new(ProtectedProgramSecretResolver::new(
        InMemoryProtectedSecretBackend::default(),
    ));
    RuntimeBuilder::sqlite_defaults()
        .with_database_url(db_url)
        .with_sqlite_runtime_state_store(store)
        .with_workspace_root(workspace)
        .with_skill_discovery_tools_enabled(false)
        .with_program_secret_resolver(resolver)
        .with_sandbox_runtime_bootstrap(SandboxRuntimeBootstrapConfig {
            profile_dir: profile,
            sandbox: SandboxProfileConfig::default_personal_native(),
            approval: ApprovalProfileConfig::default_personal_supervised(),
        })
        .build_with_chat_model(StubChatModel)
        .await
}

async fn store_artifact(
    profile: &Path,
    workspace_id: &str,
    session_id: &str,
    run_id: &str,
    stdout: &str,
    stderr: &str,
) -> Result<()> {
    let store = LocalProgramOutputArtifactStore::new(profile)?;
    store
        .store_run_output(StoreProgramOutputCommand {
            workspace_id: workspace_id.to_owned(),
            session_id: session_id.to_owned(),
            run_id: run_id.to_owned(),
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
            redacted_secret_count: 0,
            executor_truncated: false,
            max_bytes: 1024 * 1024,
        })
        .await?;
    Ok(())
}

#[tokio::test]
async fn read_session_output_artifact_slice_enforces_ids_bounds_and_isolation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let app = build_app(dir.path(), |_| {}).await?;
    let profile = dir.path().join("profile");
    let session = app.session().start_session().await?;
    let second = app.session().start_session().await?;
    store_artifact(
        &profile,
        &session.workspace_id,
        &session.session_id,
        "shell_page1",
        "line-1\nneedle-line\nline-3\n",
        "err-line\n",
    )
    .await?;
    store_artifact(
        &profile,
        &session.workspace_id,
        &session.session_id,
        "run_large_page",
        &"x".repeat(40_000),
        "",
    )
    .await?;

    let first = app
        .read_session_output_artifact_slice(
            session.session_id.clone(),
            "shell_page1".to_owned(),
            ProgramOutputStream::Stdout,
            0,
            6,
            None,
        )
        .await?;
    assert_eq!(first.artifact_id, "shell_page1");
    assert_eq!(first.stream, ProgramOutputStream::Stdout);
    assert_eq!(first.offset_bytes, 0);
    assert_eq!(first.content, "line-1");
    assert_eq!(first.next_offset_bytes, 6);
    assert_eq!(first.total_bytes, 26);
    assert!(first.truncated);
    assert!(!first.content.contains(dir.path().to_string_lossy().as_ref()));

    let rest = app
        .read_session_output_artifact_slice(
            session.session_id.clone(),
            "shell_page1".to_owned(),
            ProgramOutputStream::Stdout,
            6,
            1024,
            None,
        )
        .await?;
    assert_eq!(rest.content, "\nneedle-line\nline-3\n");
    assert_eq!(rest.next_offset_bytes, 26);
    assert!(!rest.truncated);

    let filtered = app
        .read_session_output_artifact_slice(
            session.session_id.clone(),
            "shell_page1".to_owned(),
            ProgramOutputStream::Stdout,
            0,
            32 * 1024,
            Some("needle".to_owned()),
        )
        .await?;
    assert_eq!(filtered.content, "needle-line\n");
    assert_eq!(filtered.next_offset_bytes, 26);

    let stderr = app
        .read_session_output_artifact_slice(
            session.session_id.clone(),
            "shell_page1".to_owned(),
            ProgramOutputStream::Stderr,
            0,
            1024,
            None,
        )
        .await?;
    assert_eq!(stderr.stream, ProgramOutputStream::Stderr);
    assert_eq!(stderr.content, "err-line\n");
    assert_eq!(stderr.total_bytes, 9);

    let large = app
        .read_session_output_artifact_slice(
            session.session_id.clone(),
            "run_large_page".to_owned(),
            ProgramOutputStream::Stdout,
            0,
            1_000_000,
            None,
        )
        .await?;
    assert_eq!(large.content.len(), 32 * 1024);
    assert_eq!(large.next_offset_bytes, 32 * 1024);
    assert_eq!(large.total_bytes, 40_000);
    assert!(large.truncated);

    let too_long_grep = "g".repeat(257);
    let error = app
        .read_session_output_artifact_slice(
            session.session_id.clone(),
            "shell_page1".to_owned(),
            ProgramOutputStream::Stdout,
            0,
            1024,
            Some(too_long_grep),
        )
        .await
        .expect_err("grep pattern over 256 bytes must fail");
    assert!(
        error.to_string().contains("program.output_invalid_request"),
        "{error}"
    );

    let empty_grep = app
        .read_session_output_artifact_slice(
            session.session_id.clone(),
            "shell_page1".to_owned(),
            ProgramOutputStream::Stdout,
            0,
            1024,
            Some(String::new()),
        )
        .await
        .expect_err("empty grep pattern must fail");
    assert!(
        empty_grep.to_string().contains("program.output_invalid_request"),
        "{empty_grep}"
    );

    let max_length_id = format!("run_{}", "a".repeat(96));
    let over_length_id = format!("run_{}", "a".repeat(97));
    for invalid_id in [
        "bad_id",
        "run_",
        "run_has.dot",
        "shell_/x",
        "run_../x",
        over_length_id.as_str(),
    ] {
        let error = app
            .read_session_output_artifact_slice(
                session.session_id.clone(),
                invalid_id.to_owned(),
                ProgramOutputStream::Stdout,
                0,
                1024,
                None,
            )
            .await
            .expect_err("invalid artifact id must fail");
        assert!(
            error.to_string().contains("program.output_invalid_request"),
            "artifact id {invalid_id}: {error}"
        );
        assert!(!error.to_string().contains(&profile.to_string_lossy().into_owned()));
    }

    let boundary = app
        .read_session_output_artifact_slice(
            session.session_id.clone(),
            max_length_id,
            ProgramOutputStream::Stdout,
            0,
            1024,
            None,
        )
        .await
        .expect_err("valid-pattern missing artifact must be not found");
    assert!(
        boundary.to_string().contains("program.output_not_found"),
        "{boundary}"
    );

    for (session_id, artifact_id) in [
        (second.session_id.clone(), "shell_page1"),
        (session.session_id.clone(), "run_missing"),
    ] {
        let error = app
            .read_session_output_artifact_slice(
                session_id,
                artifact_id.to_owned(),
                ProgramOutputStream::Stdout,
                0,
                1024,
                None,
            )
            .await
            .expect_err("missing or cross-session artifact must fail");
        let rendered = error.to_string();
        assert!(
            rendered.contains("program.output_not_found"),
            "artifact {artifact_id}: {rendered}"
        );
        assert!(!rendered.contains("needle-line"));
        assert!(!rendered.contains(&profile.to_string_lossy().into_owned()));
        assert!(!rendered.contains("runtime-outputs"));
    }

    let invalid_session = app
        .read_session_output_artifact_slice(
            "not-a-session".to_owned(),
            "shell_page1".to_owned(),
            ProgramOutputStream::Stdout,
            0,
            1024,
            None,
        )
        .await
        .expect_err("invalid session id must fail");
    assert!(
        invalid_session.to_string().contains("session.not_found"),
        "{invalid_session}"
    );
    Ok(())
}

#[tokio::test]
async fn execpolicy_inspection_summary_matches_loaded_policy_and_redacts_diagnostics() -> Result<()>
{
    let valid = tempfile::tempdir()?;
    let app = build_app(valid.path(), |profile| {
        std::fs::write(
            profile.join("execpolicy.toml"),
            "schema_version = 1\ndisabled_families = [\"build_inspect\"]\n\n[[custom_rules]]\nfamily = \"custom_docs_read\"\nexecutable = \"pandoc\"\nsubcommand_prefix = [\"--version\"]\ndenied_flags = [\"-o\"]\n",
        )
        .expect("valid execpolicy");
    })
    .await?;
    let loaded = load_execpolicy(&valid.path().join("profile"));
    let summary = app.execpolicy_inspection_summary();
    assert_eq!(summary.enabled, loaded.policy.enabled);
    assert_eq!(summary.execpolicy_digest, loaded.digest.as_str());
    assert_eq!(summary.argument_matching, "exact");
    assert!(summary.diagnostics.is_empty());
    assert_eq!(summary.families.len(), loaded.policy.rules.len());
    for (summary_rule, rule) in summary.families.iter().zip(loaded.policy.rules.iter()) {
        assert_eq!(summary_rule.family, rule.family);
        assert_eq!(summary_rule.executable, rule.executable);
        assert_eq!(summary_rule.subcommand_prefixes, rule.subcommand_prefixes);
        assert_eq!(summary_rule.denied_flags, rule.denied_flags);
        assert_eq!(summary_rule.version_only, rule.version_only);
    }
    assert!(summary
        .families
        .iter()
        .any(|rule| rule.family == "custom_docs_read"));
    assert!(!summary
        .families
        .iter()
        .any(|rule| rule.family == "build_inspect"));

    let marker = "EXECPOLICY_SECRET_MARKER";
    let invalid = tempfile::tempdir()?;
    let app = build_app(invalid.path(), |profile| {
        std::fs::write(
            profile.join("execpolicy.toml"),
            format!("schema_version = 1\nsecret_marker = \"{marker}\"\n"),
        )
        .expect("invalid execpolicy");
    })
    .await?;
    let loaded = load_execpolicy(&invalid.path().join("profile"));
    let summary = app.execpolicy_inspection_summary();
    assert!(!summary.enabled);
    assert!(summary.families.is_empty());
    assert_eq!(summary.execpolicy_digest, loaded.digest.as_str());
    assert_eq!(
        summary.diagnostics,
        vec!["execpolicy.config_invalid".to_owned()]
    );
    let rendered = serde_json::to_string(&summary)?;
    assert!(!rendered.contains(marker));
    let profile = invalid.path().join("profile");
    assert!(!rendered.contains(&profile.to_string_lossy().into_owned()));
    assert!(!rendered.contains("execpolicy.toml"));
    Ok(())
}
