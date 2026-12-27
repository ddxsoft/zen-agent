use anyhow::Result;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use zen_agent_adapters::{
    EncryptedFileSecretBackend, EncryptedFileSecretConfig, McpOAuthProtectedTokenStore,
    ProtectedSecretBackend, RepositorySecrets, SecretBackendPreflightError,
    SYSTEMD_KEK_CREDENTIAL_NAME,
};
use zen_agent_ports::RepositorySecretsPort;

fn write_kek_file(path: &std::path::Path, content: &[u8], mode: u32) -> Result<()> {
    std::fs::write(path, content)?;
    #[cfg(unix)]
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

#[tokio::test]
async fn encrypted_file_secret_backend_roundtrips_secrets_with_0600_storage_and_no_plaintext(
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let kek_path = temp.path().join("secret.kek");
    let store_path = temp.path().join("secrets.enc.json");
    write_kek_file(&kek_path, &[0x42u8; 32], 0o600)?;

    let backend = EncryptedFileSecretBackend::new(EncryptedFileSecretConfig::from_paths(
        store_path.clone(),
        kek_path.clone(),
    ));
    backend.preflight()?;
    assert_eq!(backend.get_secret("missing").await?, None);

    let repo_ref = format!("zen-agent.repository.v1:{}", uuid::Uuid::new_v4());
    let repo_secrets = RepositorySecrets::new(backend.clone());
    repo_secrets
        .put(&repo_ref, "ghp_super_secret_pat_12345")
        .await?;

    let raw_file = std::fs::read_to_string(&store_path)?;
    assert!(
        !raw_file.contains("ghp_super_secret_pat_12345"),
        "secret plaintext must never be written to disk"
    );
    #[cfg(unix)]
    {
        let store_mode = std::fs::symlink_metadata(&store_path)?.permissions().mode() & 0o777;
        assert_eq!(store_mode, 0o600, "encrypted store file must be 0600");
    }

    // Reopen fresh instance to prove persistence across restarts
    let reopened = EncryptedFileSecretBackend::new(EncryptedFileSecretConfig::from_paths(
        store_path.clone(),
        kek_path.clone(),
    ));
    let reopened_repo = RepositorySecrets::new(reopened.clone());
    assert_eq!(
        reopened_repo.get(&repo_ref).await?,
        "ghp_super_secret_pat_12345"
    );

    // Also verify McpOAuthProtectedTokenStore shares the same headless backend cleanly
    let _oauth_store = McpOAuthProtectedTokenStore::new(reopened.clone());
    reopened
        .set_secret("mcp-oauth:v1:srv:abc:access", "oauth_access_token_xyz")
        .await?;
    assert_eq!(
        reopened
            .get_secret("mcp-oauth:v1:srv:abc:access")
            .await?
            .as_deref(),
        Some("oauth_access_token_xyz")
    );

    // Delete works and leaves sibling entries intact
    reopened_repo.delete(&repo_ref).await?;
    assert!(reopened_repo.get(&repo_ref).await.is_err());
    assert_eq!(
        reopened
            .get_secret("mcp-oauth:v1:srv:abc:access")
            .await?
            .as_deref(),
        Some("oauth_access_token_xyz")
    );
    Ok(())
}

#[tokio::test]
async fn encrypted_file_secret_backend_prefers_systemd_credentials_directory_and_supports_hex_kek(
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let creds_dir = temp.path().join("creds");
    std::fs::create_dir_all(&creds_dir)?;
    let systemd_kek = creds_dir.join(SYSTEMD_KEK_CREDENTIAL_NAME);
    // 64 hex chars = 32 bytes
    write_kek_file(&systemd_kek, "0123456789abcdef".repeat(4).as_bytes(), 0o400)?;

    let fallback_kek = temp.path().join("missing.kek");
    let store_path = temp.path().join("secrets.enc.json");
    let mut config = EncryptedFileSecretConfig::from_paths(store_path, fallback_kek);
    config.credentials_directory = Some(creds_dir);

    let backend = EncryptedFileSecretBackend::new(config);
    backend.preflight()?;
    backend.set_secret("k1", "v1").await?;
    assert_eq!(backend.get_secret("k1").await?.as_deref(), Some("v1"));
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn encrypted_file_secret_backend_rejects_insecure_unix_kek_permissions() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let kek_path = temp.path().join("secret.kek");
    let store_path = temp.path().join("secrets.enc.json");

    for bad_mode in [0o640, 0o644, 0o604, 0o660] {
        write_kek_file(&kek_path, &[0x11u8; 32], bad_mode)?;
        let backend = EncryptedFileSecretBackend::new(EncryptedFileSecretConfig::from_paths(
            store_path.clone(),
            kek_path.clone(),
        ));
        assert_eq!(
            backend.preflight(),
            Err(SecretBackendPreflightError::KekInsecurePermissions),
            "mode {bad_mode:o} must fail closed"
        );
        assert!(backend.validate_existing_if_present().is_err());
        assert!(backend.set_secret("a", "b").await.is_err());
    }

    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn encrypted_file_secret_backend_rejects_non_regular_kek() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let store_path = temp.path().join("secrets.enc.json");
    let real_kek = temp.path().join("real.kek");
    write_kek_file(&real_kek, &[0x22u8; 32], 0o600)?;
    let link_kek = temp.path().join("link.kek");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&real_kek, &link_kek)?;
    #[cfg(windows)]
    if let Err(error) = std::os::windows::fs::symlink_file(&real_kek, &link_kek) {
        // Creating symlinks requires Developer Mode or SeCreateSymbolicLinkPrivilege.
        if error.raw_os_error() != Some(1314) {
            return Err(error.into());
        }
        // Still exercise rejection of a non-regular KEK without that privilege.
        std::fs::create_dir(&link_kek)?;
    }
    let link_backend = EncryptedFileSecretBackend::new(EncryptedFileSecretConfig::from_paths(
        store_path.clone(),
        link_kek,
    ));
    assert_eq!(
        link_backend.preflight(),
        Err(SecretBackendPreflightError::KekInsecurePermissions)
    );

    Ok(())
}

#[tokio::test]
async fn encrypted_file_secret_backend_rejects_invalid_kek_and_tampering() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let kek_path = temp.path().join("secret.kek");
    let store_path = temp.path().join("secrets.enc.json");
    // Invalid KEK length must fail closed
    write_kek_file(&kek_path, b"too-short", 0o600)?;
    let bad_len = EncryptedFileSecretBackend::new(EncryptedFileSecretConfig::from_paths(
        store_path.clone(),
        kek_path.clone(),
    ));
    assert_eq!(
        bad_len.preflight(),
        Err(SecretBackendPreflightError::KekInvalidFormat)
    );

    // Tampered ciphertext / cross-key substitution must fail AAD authentication
    write_kek_file(&kek_path, &[0x33u8; 32], 0o600)?;
    let good = EncryptedFileSecretBackend::new(EncryptedFileSecretConfig::from_paths(
        store_path.clone(),
        kek_path.clone(),
    ));
    good.set_secret("account-a", "secret-a").await?;
    let mut doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&store_path)?)?;
    let entry_a = doc["entries"]["account-a"].clone();
    doc["entries"]["account-b"] = entry_a;
    std::fs::write(&store_path, serde_json::to_vec_pretty(&doc)?)?;
    assert!(
        good.get_secret("account-b").await.is_err(),
        "AAD must reject moving ciphertext from account-a to account-b"
    );
    Ok(())
}
