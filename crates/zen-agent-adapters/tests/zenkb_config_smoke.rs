use anyhow::Result;
use std::{fs, net::IpAddr, path::Path};
use tempfile::TempDir;
use zen_agent_adapters::{
    load_knowledge_credential_definitions, parse_zenkb_configs, validate_zenkb_endpoint,
};
use zen_agent_domain::{
    CredentialKind, CredentialScope, CredentialSource, KnowledgeBackendId,
    KnowledgeBackendSourceScope,
};

const CONFIG: &str = include_str!("../../../examples/knowledge/zenkb.toml");
fn write(root: &Path, name: &str, text: &str) -> Result<()> {
    fs::create_dir_all(root.join("knowledge"))?;
    fs::write(root.join("knowledge").join(name), text)?;
    Ok(())
}
fn id() -> KnowledgeBackendId {
    KnowledgeBackendId::new("zenkb-local").unwrap()
}

#[test]
fn endpoint_accepts_only_explicit_canonical_authorities() {
    let allowed: Vec<IpAddr> = ["127.0.0.1", "::1"]
        .iter()
        .map(|s| s.parse().unwrap())
        .collect();
    for valid in [
        "http://127.0.0.1:8768/api/v1",
        "http://[::1]:8768/api/v1/",
        "https://kb.example/api/v1",
    ] {
        assert!(validate_zenkb_endpoint(valid, &allowed).is_ok(), "{valid}");
    }
    for invalid in [
        "http://user:secret@127.0.0.1/api/v1",
        "http://@127.0.0.1/api/v1",
        "http://169.254.169.254/api/v1",
        "http://192.0.2.1/api/v1",
        "http://kb.example/api/v1",
        "file:///tmp/zenkb",
        "http://127.0.0.1:99999/api/v1",
        "http://127.0.0.1/api/v1?q=1",
        "http://127.0.0.1/api/v1#x",
        "http://127.0.0.1/api/v1/../v1",
        "http://127.0.0.1/api/%76%31",
        "http://127.0.0.1/api/v1/%2e%2e/v1",
        "http://127.0.0.1/api/v1//",
        "http://127.0.0.1\\api\\v1",
    ] {
        assert!(
            validate_zenkb_endpoint(invalid, &allowed).is_err(),
            "{invalid}"
        );
    }
    assert!(
        validate_zenkb_endpoint("https://192.0.2.1/api/v1", &["192.0.2.1".parse().unwrap()])
            .is_ok()
    );
    assert!(validate_zenkb_endpoint("http://127.0.0.1/api/v1", &[]).is_err());
}

#[test]
fn optional_http_configuration_is_static_and_keeps_the_profile_anchor() -> Result<()> {
    let profile = TempDir::new()?;
    let workspace = TempDir::new()?;
    write(profile.path(), "kb.toml", CONFIG)?;
    let parsed = parse_zenkb_configs(profile.path(), workspace.path())?;
    assert!(parsed.validation_errors.is_empty());
    assert_eq!(parsed.effective.len(), 1);
    let cfg = &parsed.effective[&id()];
    assert_eq!(cfg.source_scope, KnowledgeBackendSourceScope::Profile);
    assert_eq!(cfg.endpoint.as_str(), "http://127.0.0.1:8768/api/v1");
    assert_eq!(cfg.collection_ids.len(), 1);
    assert_eq!(cfg.credential_env, "ZENKB_LOCAL_KEY");
    assert_eq!(parsed.profile_authorizations[&id()].max_top_k, 20);
    let definitions = load_knowledge_credential_definitions(profile.path())?;
    assert_eq!(definitions.len(), 1);
    let d = &definitions[0];
    assert_eq!(d.scope, CredentialScope::Knowledge);
    assert_eq!(d.kind, CredentialKind::BearerToken);
    assert_eq!(d.source, CredentialSource::Env);
    assert_eq!(d.env_key.as_deref(), Some("ZENKB_LOCAL_KEY"));
    Ok(())
}

#[test]
fn missing_unknown_mixed_and_out_of_bounds_fields_are_rejected() -> Result<()> {
    for field in [
        "endpoint",
        "expected_instance_id",
        "allowed_addresses",
        "collection_ids",
        "credential_refs",
        "credential_env",
        "trust_policy_ref",
    ] {
        let profile = TempDir::new()?;
        let workspace = TempDir::new()?;
        let malformed = CONFIG
            .lines()
            .filter(|line| !line.starts_with(&format!("{field} =")))
            .collect::<Vec<_>>()
            .join("\n");
        write(profile.path(), "kb.toml", &malformed)?;
        let parsed = parse_zenkb_configs(profile.path(), workspace.path())?;
        assert!(parsed.effective.is_empty(), "{field}");
        assert!(!parsed.validation_errors.is_empty(), "{field}");
    }
    for (from, to) in [
        (
            "collection_ids = [\"22222222-2222-4222-8222-222222222222\"]",
            "collection_ids = []",
        ),
        (
            "credential_refs = [\"zenkb-local\"]",
            "credential_refs = []",
        ),
        (
            "credential_refs = [\"zenkb-local\"]",
            "credential_refs = [\"a\", \"b\"]",
        ),
        ("max_top_k = 20", "max_top_k = 21"),
        ("max_result_count = 20", "max_result_count = 0"),
        ("allow_network = true", "allow_network = false"),
        ("allow_local_process = false", "allow_local_process = true"),
        ("ZENKB_LOCAL_KEY", "invalid env key=secret"),
        ("11111111-1111-4111-8111-111111111111", "not-uuid"),
        ("max_result_bytes = 262144", "max_result_bytes = 262145"),
    ] {
        let profile = TempDir::new()?;
        let workspace = TempDir::new()?;
        write(profile.path(), "kb.toml", &CONFIG.replace(from, to))?;
        let parsed = parse_zenkb_configs(profile.path(), workspace.path())?;
        assert!(parsed.effective.is_empty(), "{to}");
        assert!(!parsed.validation_errors.is_empty());
    }
    for extra in [
        "root = \"docs\"",
        "secret = \"must-not-be-accepted\"",
        "unexpected = true",
    ] {
        let profile = TempDir::new()?;
        let workspace = TempDir::new()?;
        write(profile.path(), "kb.toml", &format!("{CONFIG}\n{extra}\n"))?;
        let parsed = parse_zenkb_configs(profile.path(), workspace.path())?;
        assert!(parsed.effective.is_empty());
        assert!(!parsed.validation_errors.is_empty());
        assert!(!format!("{:?}", parsed.validation_errors).contains("must-not-be-accepted"));
    }
    Ok(())
}

#[test]
fn workspace_can_only_narrow_authorized_configuration() -> Result<()> {
    let profile = TempDir::new()?;
    let workspace = TempDir::new()?;
    write(profile.path(), "kb.toml", CONFIG)?;
    let narrowed = CONFIG
        .replace("max_top_k = 20", "max_top_k = 8")
        .replace("enabled = true", "enabled = false");
    write(&workspace.path().join(".zen-agent"), "kb.toml", &narrowed)?;
    let parsed = parse_zenkb_configs(profile.path(), workspace.path())?;
    assert!(parsed.validation_errors.is_empty());
    assert_eq!(parsed.effective[&id()].max_top_k, 8);
    assert!(!parsed.effective[&id()].policy.enabled);
    assert_eq!(parsed.profile_authorizations[&id()].max_top_k, 20);
    assert!(parsed.profile_authorizations[&id()].policy.enabled);
    assert_eq!(
        parsed.effective[&id()].source_scope,
        KnowledgeBackendSourceScope::Workspace
    );
    assert_eq!(
        parsed
            .source_evidence
            .iter()
            .filter(|e| e.final_source)
            .count(),
        1
    );
    for (from, to) in [
        ("127.0.0.1:8768", "127.0.0.1:9999"),
        ("ZENKB_LOCAL_KEY", "OTHER_KEY"),
        (
            "11111111-1111-4111-8111-111111111111",
            "44444444-4444-4444-8444-444444444444",
        ),
        (
            "33333333-3333-4333-8333-333333333333",
            "44444444-4444-4444-8444-444444444444",
        ),
        (
            "credential_refs = [\"zenkb-local\"]",
            "credential_refs = [\"other\"]",
        ),
        (
            "allowed_addresses = [\"127.0.0.1\"]",
            "allowed_addresses = [\"127.0.0.1\", \"::1\"]",
        ),
        (
            "22222222-2222-4222-8222-222222222222",
            "44444444-4444-4444-8444-444444444444",
        ),
        ("allow_degraded = false", "allow_degraded = true"),
        ("本机知识服务", "changed title"),
    ] {
        write(
            &workspace.path().join(".zen-agent"),
            "kb.toml",
            &CONFIG.replace(from, to),
        )?;
        let parsed = parse_zenkb_configs(profile.path(), workspace.path())?;
        assert!(parsed.effective.is_empty(), "{to}");
        assert!(!parsed.validation_errors.is_empty());
        assert_eq!(parsed.profile_authorizations.len(), 1);
    }
    Ok(())
}

#[test]
fn workspace_without_profile_is_not_a_network_authorization() -> Result<()> {
    let profile = TempDir::new()?;
    let workspace = TempDir::new()?;
    write(&workspace.path().join(".zen-agent"), "kb.toml", CONFIG)?;
    let parsed = parse_zenkb_configs(profile.path(), workspace.path())?;
    assert!(parsed.effective.is_empty());
    assert!(parsed.profile_authorizations.is_empty());
    assert_eq!(parsed.validation_errors.len(), 1);
    Ok(())
}

#[test]
fn same_physical_profile_directory_is_loaded_once_as_authorization() -> Result<()> {
    let workspace = TempDir::new()?;
    let profile = workspace.path().join(".zen-agent");
    write(&profile, "kb.toml", CONFIG)?;
    let parsed = parse_zenkb_configs(&profile, workspace.path())?;
    assert_eq!(parsed.effective.len(), 1);
    assert_eq!(parsed.profile_authorizations.len(), 1);
    assert_eq!(parsed.source_evidence.len(), 1);
    assert!(parsed.validation_errors.is_empty());
    Ok(())
}

#[test]
fn duplicate_backend_and_credential_references_fail_closed() -> Result<()> {
    let profile = TempDir::new()?;
    let workspace = TempDir::new()?;
    write(profile.path(), "a.toml", CONFIG)?;
    write(profile.path(), "b.toml", CONFIG)?;
    let parsed = parse_zenkb_configs(profile.path(), workspace.path())?;
    assert!(parsed.effective.is_empty());
    assert_eq!(parsed.validation_errors.len(), 2);
    let other = CONFIG.replace("backend_id = \"zenkb-local\"", "backend_id = \"other\"");
    write(profile.path(), "b.toml", &other)?;
    assert!(load_knowledge_credential_definitions(profile.path()).is_err());
    let parsed = parse_zenkb_configs(profile.path(), workspace.path())?;
    assert!(parsed.effective.is_empty());
    assert_eq!(parsed.validation_errors.len(), 2);
    Ok(())
}

#[test]
fn mixed_adapter_duplicate_and_kind_change_cannot_bypass_the_anchor() -> Result<()> {
    let profile = TempDir::new()?;
    let workspace = TempDir::new()?;
    write(profile.path(), "a.toml", CONFIG)?;
    let fs_config="backend_id = \"zenkb-local\"\nadapter_kind = \"filesystem\"\ndisplay_name = \"FS\"\nroot = \"docs\"\n";
    write(profile.path(), "b.toml", fs_config)?;
    assert!(parse_zenkb_configs(profile.path(), workspace.path())?
        .effective
        .is_empty());
    fs::remove_file(profile.path().join("knowledge/b.toml"))?;
    write(&workspace.path().join(".zen-agent"), "b.toml", fs_config)?;
    let parsed = parse_zenkb_configs(profile.path(), workspace.path())?;
    assert!(parsed.effective.is_empty());
    assert!(!parsed.validation_errors.is_empty());
    Ok(())
}

#[test]
fn parsing_an_offline_optional_backend_makes_zero_connections() -> Result<()> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let profile = TempDir::new()?;
    let workspace = TempDir::new()?;
    let config = CONFIG.replace("127.0.0.1:8768", &listener.local_addr()?.to_string());
    write(profile.path(), "kb.toml", &config)?;
    let parsed = parse_zenkb_configs(profile.path(), workspace.path())?;
    let definitions = load_knowledge_credential_definitions(profile.path())?;
    assert_eq!(parsed.effective.len(), 1);
    assert_eq!(definitions.len(), 1);
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    Ok(())
}

#[test]
fn workspace_may_shrink_collections_but_not_expand_them_or_limits() -> Result<()> {
    let profile = TempDir::new()?;
    let workspace = TempDir::new()?;
    let two=CONFIG.replace("collection_ids = [\"22222222-2222-4222-8222-222222222222\"]",
        "collection_ids = [\"22222222-2222-4222-8222-222222222222\", \"44444444-4444-4444-8444-444444444444\"]");
    write(
        profile.path(),
        "kb.toml",
        &two.replace("max_top_k = 20", "max_top_k = 8"),
    )?;
    let narrowed = CONFIG.replace("max_top_k = 20", "max_top_k = 8");
    write(&workspace.path().join(".zen-agent"), "kb.toml", &narrowed)?;
    let parsed = parse_zenkb_configs(profile.path(), workspace.path())?;
    assert_eq!(parsed.profile_authorizations[&id()].collection_ids.len(), 2);
    assert_eq!(parsed.effective[&id()].collection_ids.len(), 1);
    write(&workspace.path().join(".zen-agent"), "kb.toml", CONFIG)?;
    let parsed = parse_zenkb_configs(profile.path(), workspace.path())?;
    assert!(parsed.effective.is_empty());
    assert_eq!(parsed.profile_authorizations[&id()].max_top_k, 8);
    Ok(())
}
