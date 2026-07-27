use std::path::{Path, PathBuf};

use anyhow::Result;
use tempfile::TempDir;
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{filesystem_knowledge_capabilities, FilesystemKnowledgeRetriever};
use zen_agent_domain::{
    KnowledgeAdapterKind, KnowledgeBackendAccessPolicy, KnowledgeBackendCapabilities,
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeBackendLocation,
    KnowledgeBackendPolicy, KnowledgeBackendSourceScope, KnowledgeMetadata,
    KnowledgePromptRetrievalPolicy, KnowledgeQuery, KnowledgeQueryText, KnowledgeReasonCode,
    KnowledgeRequestOrigin, KnowledgeRequestScope, KnowledgeSearchState, KnowledgeSourceId,
    KnowledgeTitle, KnowledgeUri, WorkspaceId,
};
use zen_agent_ports::KnowledgeRetrieverPort;

fn copy_tree(source: &Path, target: &Path) -> Result<()> {
    std::fs::create_dir_all(target)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let destination = target.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &destination)?;
        } else {
            std::fs::copy(entry.path(), destination)?;
        }
    }
    Ok(())
}

fn fixture_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("knowledge")
        .join("basic")
}

fn filesystem_descriptor(
    backend_id: &str,
    backend_root: PathBuf,
) -> Result<KnowledgeBackendDescriptor> {
    KnowledgeBackendDescriptor::new(
        KnowledgeBackendId::new(backend_id)?,
        KnowledgeTitle::new(format!("{backend_id} filesystem"))?,
        KnowledgeAdapterKind::new("filesystem")?,
        KnowledgeBackendPolicy {
            enabled: true,
            required: false,
            prompt_retrieval: KnowledgePromptRetrievalPolicy::Disabled,
        },
        KnowledgeBackendLocation::FilesystemRoot(backend_root),
        KnowledgeBackendSourceScope::Workspace,
        Vec::new(),
        None,
        KnowledgeBackendAccessPolicy {
            allow_network: false,
            allow_local_process: false,
        },
        filesystem_knowledge_capabilities(),
    )
}

fn trusted_query(
    authorization_root: PathBuf,
    backend_id: &str,
    text: &str,
    deadline: OffsetDateTime,
) -> Result<KnowledgeQuery> {
    let backend_id = KnowledgeBackendId::new(backend_id)?;
    KnowledgeQuery::new(
        KnowledgeRequestScope::from_trusted_context(
            WorkspaceId("workspace".to_owned()),
            authorization_root,
            None,
            KnowledgeRequestOrigin::Operator,
            [backend_id.clone()],
        )?,
        KnowledgeQueryText::new(text)?,
        vec![backend_id],
        Vec::new(),
        KnowledgeMetadata::empty(),
        10,
        4_096,
        deadline,
    )
}

fn error_text<T>(result: Result<T>) -> String {
    match result {
        Ok(_) => panic!("operation must be rejected"),
        Err(error) => error.to_string(),
    }
}

#[tokio::test]
async fn filesystem_constructor_freezes_capability_and_security_contract() -> Result<()> {
    let authorization = TempDir::new()?;
    let backend_root = authorization.path().join("docs");
    copy_tree(&fixture_root(), &backend_root)?;

    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", backend_root.clone())?,
        authorization.path().to_path_buf(),
    )?;
    assert_eq!(
        retriever.capabilities().await?,
        filesystem_knowledge_capabilities()
    );

    let valid = filesystem_descriptor("docs", backend_root.clone())?;
    let mut wrong_kind = valid.clone();
    wrong_kind.adapter_kind = KnowledgeAdapterKind::new("other")?;
    let mut endpoint = valid.clone();
    endpoint.location =
        KnowledgeBackendLocation::Endpoint(KnowledgeUri::new("https://example.invalid")?);
    let mut credential = valid.clone();
    credential
        .credential_refs
        .push(zen_agent_domain::CredentialReference::new("secret")?);
    let mut network = valid.clone();
    network.access_policy.allow_network = true;
    let mut capability = valid;
    capability.capabilities = KnowledgeBackendCapabilities::new(
        false, false, false, false, true, true, true, 4_096, 50, 50, 262_144,
    )?;
    for invalid in [wrong_kind, endpoint, credential, network, capability] {
        assert_eq!(
            error_text(FilesystemKnowledgeRetriever::new(
                invalid,
                authorization.path().to_path_buf()
            )),
            "filesystem knowledge backend configuration rejected"
        );
    }

    Ok(())
}

#[tokio::test]
async fn filesystem_rejects_root_scope_and_symlink_escape() -> Result<()> {
    let authorization = TempDir::new()?;
    let outside = TempDir::new()?;
    let backend_root = authorization.path().join("docs");
    copy_tree(&fixture_root(), &backend_root)?;

    assert_eq!(
        error_text(FilesystemKnowledgeRetriever::new(
            filesystem_descriptor("outside", outside.path().to_path_buf())?,
            authorization.path().to_path_buf(),
        )),
        "filesystem knowledge backend configuration rejected"
    );

    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", backend_root.clone())?,
        authorization.path().to_path_buf(),
    )?;
    let other_scope = TempDir::new()?;
    let scope_error = retriever
        .search(trusted_query(
            other_scope.path().to_path_buf(),
            "docs",
            "workspace",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await
        .expect_err("different trusted root must be rejected");
    assert_eq!(
        scope_error.to_string(),
        "filesystem knowledge scope rejected"
    );
    assert!(!scope_error
        .to_string()
        .contains(authorization.path().to_string_lossy().as_ref()));
    assert!(KnowledgeSourceId::new("C:/secret.txt").is_err());
    assert!(KnowledgeSourceId::new("/secret.txt").is_err());

    let expired = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "workspace",
            OffsetDateTime::now_utc() - Duration::seconds(1),
        )?)
        .await?;
    assert_eq!(expired.diagnostics.state, KnowledgeSearchState::Timeout);
    assert_eq!(
        expired.diagnostics.reason_code,
        KnowledgeReasonCode::BackendTimeout
    );

    let outside_target = outside.path().join("outside.md");
    std::fs::write(&outside_target, "outside-content-must-not-leak")?;
    create_file_symlink(&outside_target, &backend_root.join("escape.md"))?;
    let escaped = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "outside-content",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await?;
    assert_eq!(escaped.diagnostics.state, KnowledgeSearchState::Degraded);
    assert_eq!(
        escaped
            .diagnostics
            .message
            .as_ref()
            .map(|value| value.as_str()),
        Some("filesystem knowledge scan omitted entries")
    );
    let rendered = format!("{escaped:?}");
    assert!(!rendered.contains("outside-content-must-not-leak"));
    assert!(!rendered.contains(outside.path().to_string_lossy().as_ref()));

    Ok(())
}

#[tokio::test]
async fn filesystem_discovery_filters_secrets_formats_and_bounds() -> Result<()> {
    let authorization = TempDir::new()?;
    let backend_root = authorization.path().join("docs");
    copy_tree(&fixture_root(), &backend_root)?;
    std::fs::write(backend_root.join("oversized.md"), vec![b'x'; 65_536 + 1])?;
    let many = backend_root.join("many");
    std::fs::create_dir_all(&many)?;
    for index in 0..257 {
        std::fs::write(many.join(format!("{index:03}.txt")), "bounded")?;
    }
    let mut deep = backend_root.join("deep");
    for index in 0..18 {
        deep = deep.join(format!("level-{index:02}"));
        std::fs::create_dir_all(&deep)?;
    }
    std::fs::write(deep.join("too-deep.md"), "too-deep-content")?;

    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", backend_root)?,
        authorization.path().to_path_buf(),
    )?;
    let result = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "credential_value ignored unsupported too-deep-content",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await?;
    assert!(result.hits.is_empty());
    assert_eq!(result.diagnostics.state, KnowledgeSearchState::Degraded);
    assert_eq!(
        result.diagnostics.reason_code,
        KnowledgeReasonCode::SearchDegraded
    );
    assert!(result.diagnostics.truncated);
    assert_eq!(
        result
            .diagnostics
            .message
            .as_ref()
            .map(|value| value.as_str()),
        Some("filesystem knowledge scan omitted entries")
    );
    let rendered = format!("{result:?}");
    assert!(!rendered.contains("credential_value"));
    assert!(!rendered.contains("too-deep-content"));
    assert!(!rendered.contains(authorization.path().to_string_lossy().as_ref()));

    Ok(())
}

#[tokio::test]
async fn filesystem_extracts_stable_relative_citations_and_digest() -> Result<()> {
    let authorization = TempDir::new()?;
    let backend_root = authorization.path().join("docs");
    copy_tree(&fixture_root(), &backend_root)?;
    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", backend_root.clone())?,
        authorization.path().to_path_buf(),
    )?;

    let first = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "retrieves cited workspace evidence",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await?;
    let hit = first.hits.first().expect("fixture must produce one hit");
    assert_eq!(hit.citation.reference.backend_id.as_str(), "docs");
    assert!(hit.citation.reference.source_id.as_str().starts_with("fs-"));
    assert!(hit
        .citation
        .reference
        .document_id
        .as_str()
        .starts_with("doc-"));
    assert_eq!(
        hit.citation
            .reference
            .chunk_id
            .as_ref()
            .expect("chunk reference")
            .as_str(),
        "chunk-0001"
    );
    assert_eq!(hit.citation.title.as_str(), "Workspace Knowledge");
    let uri = hit
        .citation
        .reference
        .uri
        .as_ref()
        .expect("knowledge URI")
        .as_str();
    assert!(uri.starts_with("knowledge://docs/"));
    assert!(!uri.contains(authorization.path().to_string_lossy().as_ref()));

    let digest_lf = hit
        .citation
        .reference
        .content_digest
        .clone()
        .expect("content digest");
    std::fs::write(
        backend_root.join("README.md"),
        "# Workspace Knowledge\r\n\r\nZen Agent retrieves cited workspace evidence.\r\n",
    )?;
    let second = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "retrieves cited workspace evidence",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await?;
    assert_eq!(
        second.hits[0].citation.reference.content_digest.as_ref(),
        Some(&digest_lf)
    );

    let notes = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "Plain notes",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await?;
    assert_eq!(notes.hits[0].citation.title.as_str(), "notes");

    Ok(())
}

#[tokio::test]
async fn filesystem_document_identity_survives_mtime_and_content_change() -> Result<()> {
    let authorization = TempDir::new()?;
    let backend_root = authorization.path().join("docs");
    std::fs::create_dir_all(&backend_root)?;
    let document_path = backend_root.join("identity.md");
    std::fs::write(&document_path, "# Identity\n\nstable identity version one")?;
    let first_mtime =
        std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    std::fs::File::options()
        .write(true)
        .open(&document_path)?
        .set_times(std::fs::FileTimes::new().set_modified(first_mtime))?;
    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", backend_root)?,
        authorization.path().to_path_buf(),
    )?;
    let search = |text: &str| {
        trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            text,
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )
    };

    let first = retriever.search(search("stable identity")?).await?;
    let first_hit = &first.hits[0];
    let first_document_id = first_hit.citation.reference.document_id.clone();
    let first_digest = first_hit
        .citation
        .reference
        .content_digest
        .clone()
        .expect("digest");
    assert_eq!(
        first_hit.freshness.updated_at,
        Some(OffsetDateTime::from(first_mtime))
    );

    let second_mtime = first_mtime + std::time::Duration::from_secs(60);
    std::fs::File::options()
        .write(true)
        .open(&document_path)?
        .set_times(std::fs::FileTimes::new().set_modified(second_mtime))?;
    let mtime_only = retriever.search(search("stable identity")?).await?;
    assert_eq!(
        mtime_only.hits[0].citation.reference.document_id,
        first_document_id
    );
    assert_eq!(
        mtime_only.hits[0]
            .citation
            .reference
            .content_digest
            .as_ref(),
        Some(&first_digest)
    );

    std::fs::write(&document_path, "# Identity\n\nstable identity version two")?;
    let changed = retriever.search(search("stable identity")?).await?;
    assert_eq!(
        changed.hits[0].citation.reference.document_id,
        first_document_id
    );
    assert_ne!(
        changed.hits[0].citation.reference.content_digest.as_ref(),
        Some(&first_digest)
    );
    let rendered = format!("{changed:?}");
    assert!(!rendered.contains(authorization.path().to_string_lossy().as_ref()));

    Ok(())
}

#[cfg(unix)]
fn create_file_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn create_file_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}
