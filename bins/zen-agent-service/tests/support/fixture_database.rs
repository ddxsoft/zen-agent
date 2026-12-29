// The service URL names the approval fence. Fixture clients need its SQLite file.
// Use the migration API so pre-start seeds also create a valid fenced layout.
pub async fn fixture_database_url(configured_url: &str) -> anyhow::Result<String> {
    let configured = configured_url
        .strip_prefix("sqlite://")
        .ok_or_else(|| anyhow::anyhow!("expected a SQLite service URL"))?;
    let path = std::path::Path::new(configured);
    if !path.is_dir() {
        // Complete memory migration before a seed client opens the SQLite file.
        // Only the fenced bootstrap places its backup outside the authority directory.
        zen_agent_adapters::SqliteRuntimeStateStore::connect_v0200_fenced(
            path,
            zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await?;
    }
    let layout = zen_agent_adapters::migrate_approval_authority_v0200(path).await?;
    Ok(format!(
        "sqlite://{}",
        layout.database_path.to_string_lossy().replace('\\', "/")
    ))
}
