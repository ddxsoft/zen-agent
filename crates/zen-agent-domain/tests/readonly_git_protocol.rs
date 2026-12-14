use zen_agent_domain::*;

fn wire(kind: ReadonlyGitQueryKind) -> ReadonlyGitQueryWire {
    ReadonlyGitQueryWire {
        schema_revision: READONLY_GIT_QUERY_REVISION.into(),
        query_kind: kind,
        ref_name: None,
        pathspecs: vec![],
        include_branch: true,
        max_count: 20,
        scope: ReadonlyGitDiffScope::WorkingTree,
        max_output_bytes: 65_536,
    }
}

#[test]
fn v0220_git_wire_preserves_old_query_kind_and_closes_host_fields() -> anyhow::Result<()> {
    let value = wire(ReadonlyGitQueryKind::Status);
    let bytes = serde_json::to_vec(&value)?;
    assert_eq!(decode_readonly_git_query(&bytes)?, value);
    let mut json = serde_json::to_value(value)?;
    assert_eq!(json["query_kind"], "Status");
    assert_eq!(json["scope"], "working_tree");
    for name in [
        "workspace_root",
        "host_path",
        "executable",
        "argv",
        "network",
        "image",
        "env",
    ] {
        json[name] = serde_json::json!("untrusted");
        assert!(
            decode_readonly_git_query(&serde_json::to_vec(&json)?).is_err(),
            "{name}"
        );
        json.as_object_mut().unwrap().remove(name);
    }
    assert!(decode_readonly_git_query(&vec![b' '; 65_537]).is_err());
    Ok(())
}

#[test]
fn v0220_git_refs_are_literal_supported_names() {
    for value in [
        "HEAD",
        "main",
        "release/v1.2",
        "refs/heads/main",
        "refs/tags/v1",
        "功能/修复",
        "0123456789abcdef0123456789abcdef01234567",
    ] {
        assert!(validate_readonly_git_ref(value).is_ok(), "{value}");
    }
    for value in [
        "",
        "HEAD~1",
        "main^",
        "HEAD:notes.txt",
        "@{1}",
        "-main",
        "a b",
        "a\nb",
        "a..b",
        "a//b",
        "a.lock",
        ".hidden",
        "a/",
        "a\\b",
        "refs/replace/x",
        "main*",
        "main?",
    ] {
        assert!(validate_readonly_git_ref(value).is_err(), "{value}");
    }
}

#[test]
fn v0220_git_paths_are_literal_and_share_sensitive_rules() {
    for value in ["notes.txt", "src/lib.rs", ".editorconfig", "中文/说明.md"] {
        assert!(validate_readonly_git_path(value).is_ok(), "{value}");
    }
    for value in [
        "",
        "/etc/config",
        "E:/workspace/file",
        "../file",
        "src/../file",
        "src\\file",
        ":(glob)*",
        "*.rs",
        "a?",
        "a\0b",
        ".env",
        "CONFIG/.ENV.local",
        "src/.ssh/key",
        "config/credentials.json",
        "token",
        "secrets.key",
        ".git/HEAD",
    ] {
        assert!(validate_readonly_git_path(value).is_err(), "{value}");
    }
    for value in [
        ".env",
        "config\\.env.local",
        "CONFIG/.SSH/key",
        "config/token",
        "secret/secrets.key",
        // v0.30.2: offloaded program output is only readable through the
        // managed output-read tool, never through generic workspace tools.
        ".zen-agent/runtime-outputs/ws-1/sess-1/run_01.stdout",
        ".zen-agent\\runtime-outputs\\ws-1\\sess-1\\run_01.stderr",
        ".zen-agent/runtime-outputs",
        "project/.zen-agent/runtime-outputs/ws/session/run.stdout",
    ] {
        assert!(is_sensitive_workspace_path(value), "{value}");
    }
    for value in [
        "src/environment.rs",
        "docs/env.md",
        ".editorconfig",
        "config/.env-example",
        // Other `.zen-agent` subtrees stay readable for the workspace tools.
        ".zen-agent/skills/demo/SKILL.md",
        "runtime-outputs/ws-1/sess-1/run_01.stdout",
    ] {
        assert!(!is_sensitive_workspace_path(value), "{value}");
    }
}

#[test]
fn v0220_git_wire_rejects_bad_bounds_revision_and_irrelevant_fields() {
    let base = wire(ReadonlyGitQueryKind::Status);
    for output in [0, 65_537] {
        let mut value = base.clone();
        value.max_output_bytes = output;
        assert!(value.validate().is_err());
    }
    let mut value = base.clone();
    value.schema_revision = "unknown".into();
    assert!(value.validate().is_err());
    value = base.clone();
    value.ref_name = Some("HEAD".into());
    assert!(value.validate().is_err());
    value = base.clone();
    value.pathspecs = vec!["notes.txt".into()];
    assert!(value.validate().is_err());
    value = wire(ReadonlyGitQueryKind::Log);
    value.ref_name = Some("HEAD".into());
    assert!(value.validate().is_ok());
    value.max_count = 100;
    assert!(value.validate().is_ok());
    value.max_count = 101;
    assert!(value.validate().is_err());
    value.max_count = 0;
    assert!(value.validate().is_err());
    value = wire(ReadonlyGitQueryKind::Show);
    assert!(value.validate().is_err());
    value.ref_name = Some("HEAD".into());
    assert!(value.validate().is_ok());
    value.pathspecs = vec!["notes.txt".into(), "other.txt".into()];
    assert!(value.validate().is_err());
    value = wire(ReadonlyGitQueryKind::Diff);
    value.scope = ReadonlyGitDiffScope::Staged;
    assert!(value.validate().is_ok());
}
