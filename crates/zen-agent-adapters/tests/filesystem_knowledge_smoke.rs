use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Result;
use tempfile::TempDir;
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{filesystem_knowledge_capabilities, FilesystemKnowledgeRetriever};
use zen_agent_adapters::{
    filesystem_knowledge_registration, KnowledgeBackendRegistration, StaticKnowledgeBackendRegistry,
};
use zen_agent_domain::{
    KnowledgeAdapterKind, KnowledgeBackendAccessPolicy, KnowledgeBackendCapabilities,
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeBackendLocation,
    KnowledgeBackendPolicy, KnowledgeBackendSourceScope, KnowledgeMetadata,
    KnowledgePromptRetrievalPolicy, KnowledgeQuery, KnowledgeQueryText, KnowledgeReasonCode,
    KnowledgeReference, KnowledgeRequestOrigin, KnowledgeRequestScope, KnowledgeSearchState,
    KnowledgeSourceId, KnowledgeTitle, KnowledgeUri, WorkspaceId,
};
use zen_agent_ports::{
    KnowledgeBackendRegistryPort, KnowledgeRetrieverLookup, KnowledgeRetrieverPort,
};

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

fn trusted_scope(authorization_root: PathBuf, backend_id: &str) -> Result<KnowledgeRequestScope> {
    KnowledgeRequestScope::from_trusted_context(
        WorkspaceId("workspace".to_owned()),
        authorization_root,
        None,
        KnowledgeRequestOrigin::Operator,
        [KnowledgeBackendId::new(backend_id)?],
    )
}

fn error_text<T>(result: Result<T>) -> String {
    match result {
        Ok(_) => panic!("operation must be rejected"),
        Err(error) => error.to_string(),
    }
}

#[tokio::test]
async fn filesystem_natural_chinese_question_recalls_contiguous_terms() -> Result<()> {
    let root = TempDir::new()?;
    let docs = root.path().join("docs");
    std::fs::create_dir(&docs)?;
    std::fs::write(
        docs.join("transactions.md"),
        "# 存储说明\n为降低写锁占用，我们使用短事务更新数据库。",
    )?;
    std::fs::write(docs.join("spaced.md"), "数 据 库 与 事 务")?;
    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", docs)?,
        root.path().into(),
    )?;
    for text in [
        "为什么要缩短数据库事务？",
        "transaction 为什么要缩短数据库事务",
    ] {
        let response = retriever
            .search(trusted_query(
                root.path().into(),
                "docs",
                text,
                OffsetDateTime::now_utc() + Duration::seconds(10),
            )?)
            .await?;
        assert_eq!(response.hits.len(), 1, "{text}: {:?}", response.hits);
        assert_eq!(
            response.hits[0].metadata.as_map()["relative_path"],
            "transactions.md"
        );
    }
    Ok(())
}

#[tokio::test]
async fn filesystem_natural_question_at_query_budget_searches_bounded_corpus() -> Result<()> {
    let root = TempDir::new()?;
    let docs = root.path().join("docs");
    std::fs::create_dir(&docs)?;
    for index in 0..16 {
        let suffix = if index == 15 { "检查原文" } else { "" };
        std::fs::write(
            docs.join(format!("document-{index:02}.md")),
            format!("{}{}", "填充资料".repeat(4360), suffix),
        )?;
    }
    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", docs)?,
        root.path().into(),
    )?;
    let prefix: String = (0x4e00..0x4e00 + 1360).filter_map(char::from_u32).collect();
    let text = format!("{prefix}怎么检查？");
    let started = std::time::Instant::now();
    let response = retriever
        .search(trusted_query(
            root.path().into(),
            "docs",
            &text,
            OffsetDateTime::now_utc() + Duration::seconds(10),
        )?)
        .await?;
    println!(
        "filesystem 4095-byte question / 837132-byte corpus elapsed_ms={}",
        started.elapsed().as_millis()
    );
    assert_eq!(response.diagnostics.state, KnowledgeSearchState::Ready);
    assert_eq!(response.hits.len(), 1);
    assert_eq!(
        response.hits[0].metadata.as_map()["relative_path"],
        "document-15.md"
    );
    Ok(())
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
    if let Err(error) = create_file_symlink(&outside_target, &backend_root.join("escape.md")) {
        if cfg!(windows)
            && (error.kind() == std::io::ErrorKind::PermissionDenied
                || error.raw_os_error() == Some(1314))
        {
            eprintln!("SKIP filesystem symlink escape assertions: {error}");
            return Ok(());
        }
        return Err(error.into());
    }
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

fn write_ranking_fixture(root: &Path, reverse: bool) -> Result<()> {
    let mut files = vec![
        ("exact-title.md", "# alpha beta gamma\n\nunrelated"),
        ("exact-body.md", "# Exact Body\n\nalpha beta gamma"),
        ("multi-term.md", "# Multi Term\n\nalpha beta"),
        ("repeated-term.md", "# Repeated Term\n\nalpha alpha alpha"),
        ("ties/a.md", "# Tie A\n\nalpha"),
        ("ties/b.md", "# Tie B\n\nalpha"),
    ];
    if reverse {
        files.reverse();
    }
    for (relative, content) in files {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("fixture parent"))?;
        std::fs::write(path, content)?;
    }
    Ok(())
}

fn hit_identities(result: &zen_agent_domain::KnowledgeSearchResult) -> Vec<(String, String)> {
    result
        .hits
        .iter()
        .map(|hit| {
            (
                hit.metadata.as_map()["relative_path"].clone(),
                hit.citation
                    .reference
                    .chunk_id
                    .as_ref()
                    .expect("ranked chunk id")
                    .as_str()
                    .to_owned(),
            )
        })
        .collect()
}

#[tokio::test]
async fn filesystem_keyword_ranking_is_deterministic() -> Result<()> {
    let first_authorization = TempDir::new()?;
    let second_authorization = TempDir::new()?;
    let first_root = first_authorization.path().join("docs");
    let second_root = second_authorization.path().join("docs");
    write_ranking_fixture(&first_root, false)?;
    write_ranking_fixture(&second_root, true)?;
    let first_retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", first_root)?,
        first_authorization.path().to_path_buf(),
    )?;
    let second_retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", second_root)?,
        second_authorization.path().to_path_buf(),
    )?;

    let first = first_retriever
        .search(trusted_query(
            first_authorization.path().to_path_buf(),
            "docs",
            "alpha beta gamma",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await?;
    let second = second_retriever
        .search(trusted_query(
            second_authorization.path().to_path_buf(),
            "docs",
            "alpha beta gamma",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await?;
    assert_eq!(
        hit_identities(&first),
        vec![
            ("exact-title.md".to_owned(), "chunk-0001".to_owned()),
            ("exact-body.md".to_owned(), "chunk-0001".to_owned()),
            ("multi-term.md".to_owned(), "chunk-0001".to_owned()),
            ("repeated-term.md".to_owned(), "chunk-0001".to_owned()),
            ("ties/a.md".to_owned(), "chunk-0001".to_owned()),
            ("ties/b.md".to_owned(), "chunk-0001".to_owned()),
        ]
    );
    assert_eq!(hit_identities(&first), hit_identities(&second));
    assert!(first
        .hits
        .iter()
        .all(|hit| hit.relevance.score_millis.is_none()));

    Ok(())
}

#[tokio::test]
async fn v0220_chinese_query_matches_inside_continuous_body() -> Result<()> {
    let authorization = TempDir::new()?;
    let docs = authorization.path().join("docs");
    std::fs::create_dir(&docs)?;
    std::fs::write(
        docs.join("guide.md"),
        "# 功能说明\n知识库支持文档检索与引用追踪。\n",
    )?;
    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", docs)?,
        authorization.path().to_path_buf(),
    )?;
    let result = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "知识库",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await?;
    assert_eq!(result.hits.len(), 1);
    assert!(result.hits[0].excerpt.as_str().contains("知识库支持"));
    Ok(())
}

#[tokio::test]
async fn v0220_mixed_query_matches_ascii_word_boundaries() -> Result<()> {
    let authorization = TempDir::new()?;
    let docs = authorization.path().join("docs");
    std::fs::create_dir(&docs)?;
    std::fs::write(docs.join("guide.md"), "# 说明\nRust知识库支持检索。")?;
    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", docs)?,
        authorization.path().to_path_buf(),
    )?;
    for text in ["Rust知识库", "Rust 知识库", "RUST，知识库！"] {
        let result = retriever
            .search(trusted_query(
                authorization.path().to_path_buf(),
                "docs",
                text,
                OffsetDateTime::now_utc() + Duration::minutes(1),
            )?)
            .await?;
        assert_eq!(result.hits.len(), 1, "query: {text}");
    }
    Ok(())
}

#[tokio::test]
async fn v0220_chinese_ranking_preserves_exact_counts_path_and_chunk_order() -> Result<()> {
    let authorization = TempDir::new()?;
    let docs = authorization.path().join("docs");
    std::fs::create_dir(&docs)?;
    for (file, content) in [
        ("title.md", "# 知识库 检索 引用\n知识库支持查询。"),
        ("body.md", "# 说明\n知识库 检索 引用"),
        ("multi.md", "# 说明\n知识库支持检索。"),
        ("repeated.md", "# 说明\n知识库与知识库及知识库。"),
        ("a.md", "# 说明\n知识库支持写作。\n\n知识库支持编程。"),
        ("b.md", "# 说明\n知识库支持查询。"),
        ("separated.md", "# 说明\n知识……库支持查询。"),
    ] {
        std::fs::write(docs.join(file), content)?;
    }
    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", docs)?,
        authorization.path().to_path_buf(),
    )?;
    let result = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "知识库 检索 引用",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await?;
    assert_eq!(
        hit_identities(&result),
        vec![
            ("title.md".to_owned(), "chunk-0001".to_owned()),
            ("body.md".to_owned(), "chunk-0001".to_owned()),
            ("multi.md".to_owned(), "chunk-0001".to_owned()),
            ("repeated.md".to_owned(), "chunk-0001".to_owned()),
            ("a.md".to_owned(), "chunk-0001".to_owned()),
            ("a.md".to_owned(), "chunk-0002".to_owned()),
            ("b.md".to_owned(), "chunk-0001".to_owned()),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn filesystem_source_filter_top_k_and_zero_match_are_bounded() -> Result<()> {
    let authorization = TempDir::new()?;
    let backend_root = authorization.path().join("docs");
    write_ranking_fixture(&backend_root, false)?;
    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", backend_root)?,
        authorization.path().to_path_buf(),
    )?;
    let deadline = OffsetDateTime::now_utc() + Duration::minutes(1);
    let all = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "alpha",
            deadline,
        )?)
        .await?;
    assert_eq!(all.hits.len(), 6);

    let selected_source = all.hits[0].citation.reference.source_id.clone();
    let mut filtered_query = trusted_query(
        authorization.path().to_path_buf(),
        "docs",
        "alpha",
        deadline,
    )?;
    filtered_query.source_ids = vec![selected_source.clone()];
    let filtered = retriever.search(filtered_query).await?;
    assert!(!filtered.hits.is_empty());
    assert!(filtered
        .hits
        .iter()
        .all(|hit| hit.citation.reference.source_id == selected_source));

    let mut unknown_query = trusted_query(
        authorization.path().to_path_buf(),
        "docs",
        "alpha",
        deadline,
    )?;
    unknown_query.source_ids = vec![KnowledgeSourceId::new("fs-unknown")?];
    let unknown = retriever.search(unknown_query).await?;
    assert!(unknown.hits.is_empty());
    assert_eq!(unknown.diagnostics.state, KnowledgeSearchState::ZeroMatch);
    assert_eq!(
        unknown.diagnostics.reason_code,
        KnowledgeReasonCode::SearchZeroMatch
    );

    let mut top_one = trusted_query(
        authorization.path().to_path_buf(),
        "docs",
        "alpha beta gamma",
        deadline,
    )?;
    top_one.top_k = 1;
    let top_one = retriever.search(top_one).await?;
    assert_eq!(top_one.hits.len(), 1);
    assert_eq!(
        top_one.hits[0].metadata.as_map()["relative_path"],
        "exact-title.md"
    );
    assert!(top_one.diagnostics.truncated);

    let zero = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "no-such-keyword",
            deadline,
        )?)
        .await?;
    assert!(zero.hits.is_empty());
    assert_eq!(zero.diagnostics.state, KnowledgeSearchState::ZeroMatch);
    assert_eq!(
        zero.diagnostics.reason_code,
        KnowledgeReasonCode::SearchZeroMatch
    );

    Ok(())
}

#[tokio::test]
async fn filesystem_retriever_composes_with_m2_registry_ports() -> Result<()> {
    let authorization = TempDir::new()?;
    let backend_root = authorization.path().join("docs");
    copy_tree(&fixture_root(), &backend_root)?;
    let descriptor = filesystem_descriptor("docs", backend_root)?;
    let registration = KnowledgeBackendRegistration {
        descriptor: descriptor.clone(),
        retriever: Arc::new(FilesystemKnowledgeRetriever::new(
            descriptor,
            authorization.path().to_path_buf(),
        )?),
    };
    let registry: Arc<dyn KnowledgeBackendRegistryPort> = Arc::new(
        StaticKnowledgeBackendRegistry::new(vec![registration], Vec::new()),
    );
    let scope = trusted_scope(authorization.path().to_path_buf(), "docs")?;
    assert_eq!(registry.list_descriptors(&scope).await?.len(), 1);
    assert!(matches!(
        registry
            .inspect_descriptor(&scope, &KnowledgeBackendId::new("docs")?)
            .await?,
        zen_agent_ports::KnowledgeDescriptorLookup::Found(_)
    ));
    let retriever = match registry
        .resolve_retriever(&scope, &KnowledgeBackendId::new("docs")?)
        .await?
    {
        KnowledgeRetrieverLookup::Found(retriever) => retriever,
        KnowledgeRetrieverLookup::NotFound { .. } => panic!("filesystem retriever must resolve"),
    };
    let hit = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "workspace evidence",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await?;
    assert!(!hit.hits.is_empty());
    assert!(hit.hits[0].citation.reference.uri.is_some());
    let zero = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "no-such-keyword",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await?;
    assert_eq!(zero.diagnostics.state, KnowledgeSearchState::ZeroMatch);

    Ok(())
}

#[tokio::test]
async fn filesystem_fetch_returns_bounded_document_for_issued_reference() -> Result<()> {
    let authorization = TempDir::new()?;
    let backend_root = authorization.path().join("docs");
    copy_tree(&fixture_root(), &backend_root)?;
    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", backend_root)?,
        authorization.path().to_path_buf(),
    )?;
    let search = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "workspace evidence",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await?;
    let reference = search.hits[0].citation.reference.clone();
    let document = retriever
        .fetch(reference.clone())
        .await?
        .expect("issued reference should fetch");
    assert_eq!(document.citation.reference, reference);
    assert!(document
        .content
        .as_str()
        .contains("Zen Agent retrieves cited workspace evidence."));
    assert!(document.content.as_str().len() <= zen_agent_domain::MAX_KNOWLEDGE_DOCUMENT_BYTES);

    Ok(())
}

#[tokio::test]
async fn filesystem_fetch_rejects_forged_foreign_and_stale_references() -> Result<()> {
    let authorization = TempDir::new()?;
    let backend_root = authorization.path().join("docs");
    copy_tree(&fixture_root(), &backend_root)?;
    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", backend_root.clone())?,
        authorization.path().to_path_buf(),
    )?;
    let search = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "workspace evidence",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await?;
    let issued = search.hits[0].citation.reference.clone();
    assert_forged_references_are_rejected(&retriever, &issued).await?;

    std::fs::write(
        backend_root.join("README.md"),
        "# Workspace Knowledge\n\ncontent changed after citation",
    )?;
    assert!(retriever.fetch(issued).await?.is_none());
    let rendered = format!("{search:?}");
    assert!(!rendered.contains(authorization.path().to_string_lossy().as_ref()));
    assert!(!rendered.contains("content changed after citation"));

    Ok(())
}

async fn assert_forged_references_are_rejected(
    retriever: &FilesystemKnowledgeRetriever,
    issued: &KnowledgeReference,
) -> Result<()> {
    let mut forged = Vec::new();
    let mut foreign_backend = issued.clone();
    foreign_backend.backend_id = KnowledgeBackendId::new("foreign")?;
    forged.push(foreign_backend);
    let mut source = issued.clone();
    source.source_id = KnowledgeSourceId::new("fs-forged")?;
    forged.push(source);
    let mut document = issued.clone();
    document.document_id = zen_agent_domain::KnowledgeDocumentId::new("doc-forged")?;
    forged.push(document);
    let mut prefix = issued.clone();
    prefix.uri = Some(KnowledgeUri::new(
        "knowledge://foreign/README.md#chunk-0001",
    )?);
    forged.push(prefix);
    let mut traversal = issued.clone();
    traversal.uri = Some(KnowledgeUri::new(format!(
        "knowledge://{}/../outside.md#chunk-0001",
        issued.backend_id
    ))?);
    forged.push(traversal);
    let mut digest = issued.clone();
    digest.content_digest = Some(zen_agent_domain::KnowledgeContentDigest::new(
        "0".repeat(64),
    )?);
    forged.push(digest);

    let mut chunk = issued.clone();
    chunk.chunk_id = Some(zen_agent_domain::KnowledgeChunkId::new("chunk-9999")?);
    let (uri_path, _) = issued
        .uri
        .as_ref()
        .expect("issued URI")
        .as_str()
        .rsplit_once('#')
        .expect("issued chunk fragment");
    chunk.uri = Some(KnowledgeUri::new(format!("{uri_path}#chunk-9999"))?);
    forged.push(chunk);
    let mut missing_digest = issued.clone();
    missing_digest.content_digest = None;
    forged.push(missing_digest);

    for reference in forged {
        assert!(
            retriever.fetch(reference.clone()).await?.is_none(),
            "forged reference accepted: {reference:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn v0220_chinese_hit_keeps_stable_and_fresh_citation() -> Result<()> {
    let authorization = TempDir::new()?;
    let docs = authorization.path().join("docs");
    std::fs::create_dir(&docs)?;
    let path = docs.join("guide.md");
    std::fs::write(&path, "# 指南\n知识库支持文档检索。\n")?;
    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", docs)?,
        authorization.path().to_path_buf(),
    )?;
    let query = |text| {
        trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            text,
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )
    };
    let first = retriever.search(query("知识库")?).await?;
    let hit = first.hits.first().expect("Chinese hit");
    let reference = hit.citation.reference.clone();
    assert_eq!(reference.backend_id, KnowledgeBackendId::new("docs")?);
    assert!(reference.chunk_id.is_some());
    assert!(reference.content_digest.is_some());
    assert!(hit.freshness.updated_at.is_some());
    assert_eq!(
        reference.uri.as_ref().map(KnowledgeUri::as_str),
        Some("knowledge://docs/guide.md#chunk-0001")
    );
    let second = retriever.search(query("知识库支持")?).await?;
    assert_eq!(reference, second.hits[0].citation.reference);
    assert_eq!(hit.freshness, second.hits[0].freshness);
    let document = retriever
        .fetch(reference.clone())
        .await?
        .expect("fresh issued Chinese reference");
    assert_eq!(document.citation.reference, reference);
    assert_eq!(document.freshness, hit.freshness);
    assert!(document.content.as_str().contains("知识库支持文档检索。"));
    assert_forged_references_are_rejected(&retriever, &reference).await?;

    std::fs::write(&path, "# 指南\n知识库内容已变化，原引用不再匹配。\n")?;
    assert!(retriever.fetch(reference.clone()).await?.is_none());
    let changed = retriever.search(query("知识库")?).await?;
    let changed_reference = &changed.hits[0].citation.reference;
    assert_eq!(reference.source_id, changed_reference.source_id);
    assert_eq!(reference.document_id, changed_reference.document_id);
    assert_eq!(reference.chunk_id, changed_reference.chunk_id);
    assert_eq!(reference.uri, changed_reference.uri);
    assert_ne!(reference.content_digest, changed_reference.content_digest);
    assert!(retriever.fetch(changed_reference.clone()).await?.is_some());
    Ok(())
}

#[tokio::test]
async fn v0220_fetch_checks_chunk_existence_and_scanner_limit() -> Result<()> {
    let authorization = TempDir::new()?;
    let docs = authorization.path().join("docs");
    std::fs::create_dir(&docs)?;
    let paragraphs = (1..=65)
        .map(|ordinal| {
            if ordinal == 64 {
                "第六十四知识库支持检索。".to_owned()
            } else {
                format!("知识库分块{ordinal}。")
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    std::fs::write(docs.join("guide.md"), format!("# 说明\n{paragraphs}"))?;
    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", docs)?,
        authorization.path().to_path_buf(),
    )?;
    let result = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "第六十四知识库",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await?;
    assert_eq!(result.hits.len(), 1);
    let issued = result.hits[0].citation.reference.clone();
    assert_eq!(
        issued.chunk_id.as_ref().map(|id| id.as_str()),
        Some("chunk-0064")
    );
    assert!(retriever.fetch(issued.clone()).await?.is_some());
    for chunk in [
        "chunk-0000",
        "chunk-0065",
        "chunk-9999",
        "chunk-64",
        "forged",
    ] {
        let mut forged = issued.clone();
        forged.chunk_id = Some(zen_agent_domain::KnowledgeChunkId::new(chunk)?);
        forged.uri = Some(KnowledgeUri::new(format!(
            "knowledge://docs/guide.md#{chunk}"
        ))?);
        assert!(
            retriever.fetch(forged).await?.is_none(),
            "unissued or malformed chunk: {chunk}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn v0220_chinese_source_filter_and_top_k_preserve_candidate_counts() -> Result<()> {
    let authorization = TempDir::new()?;
    let docs = authorization.path().join("docs");
    std::fs::create_dir(&docs)?;
    std::fs::write(docs.join("a.md"), "# 说明\n知识库支持文档写作。")?;
    std::fs::write(docs.join("b.md"), "# 说明\n知识库支持日常编程。")?;
    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", docs)?,
        authorization.path().to_path_buf(),
    )?;
    let query = trusted_query(
        authorization.path().to_path_buf(),
        "docs",
        "知识库",
        OffsetDateTime::now_utc() + Duration::minutes(1),
    )?;
    let all = retriever.search(query.clone()).await?;
    assert_eq!(all.hits.len(), 2);
    assert_eq!(all.diagnostics.candidate_count, 2);
    assert!(!all.diagnostics.truncated);
    assert_eq!(all.hits[0].metadata.as_map()["relative_path"], "a.md");
    for hit in &all.hits {
        let mut filtered = query.clone();
        filtered.source_ids = vec![hit.citation.reference.source_id.clone()];
        let selected = retriever.search(filtered).await?;
        assert_eq!(selected.hits.len(), 1);
        assert_eq!(selected.hits[0].citation, hit.citation);
        assert_eq!(selected.hits[0].excerpt, hit.excerpt);
        assert_eq!(selected.hits[0].metadata, hit.metadata);
        assert_eq!(selected.hits[0].relevance.backend_rank, 1);
        assert_eq!(selected.diagnostics.candidate_count, 1);
        assert!(!selected.diagnostics.truncated);
    }
    let mut unknown = query.clone();
    unknown.source_ids = vec![KnowledgeSourceId::new("fs-unknown")?];
    let unknown = retriever.search(unknown).await?;
    assert!(unknown.hits.is_empty());
    assert_eq!(unknown.diagnostics.state, KnowledgeSearchState::ZeroMatch);
    assert_eq!(unknown.diagnostics.candidate_count, 0);

    let mut top_one = query;
    top_one.top_k = 1;
    let limited = retriever.search(top_one).await?;
    assert_eq!(limited.hits, vec![all.hits[0].clone()]);
    assert_eq!(limited.diagnostics.candidate_count, 2);
    assert_eq!(limited.diagnostics.returned_count, 1);
    assert!(limited.diagnostics.truncated);
    Ok(())
}

#[tokio::test]
async fn v0220_chinese_search_preserves_scope_timeout_and_degraded_states() -> Result<()> {
    let authorization = TempDir::new()?;
    let outside = TempDir::new()?;
    let docs = authorization.path().join("docs");
    std::fs::create_dir(&docs)?;
    std::fs::write(docs.join("guide.md"), "# 指南\n知识库支持检索。")?;
    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", docs.clone())?,
        authorization.path().to_path_buf(),
    )?;
    let query = trusted_query(
        authorization.path().to_path_buf(),
        "docs",
        "知识库",
        OffsetDateTime::now_utc() + Duration::minutes(1),
    )?;
    let mut expired = query.clone();
    expired.deadline = OffsetDateTime::now_utc() - Duration::seconds(1);
    let timeout = retriever.search(expired).await?;
    assert!(timeout.hits.is_empty());
    assert_eq!(timeout.diagnostics.state, KnowledgeSearchState::Timeout);
    assert_eq!(
        timeout.diagnostics.reason_code,
        KnowledgeReasonCode::BackendTimeout
    );
    let error = retriever
        .search(trusted_query(
            outside.path().to_path_buf(),
            "docs",
            "知识库",
            query.deadline,
        )?)
        .await
        .expect_err("Chinese query cannot expand the trusted root");
    assert_eq!(error.to_string(), "filesystem knowledge scope rejected");
    std::fs::write(docs.join("invalid.txt"), [0xff, 0xfe])?;
    let degraded = retriever.search(query).await?;
    assert_eq!(degraded.hits.len(), 1);
    assert_eq!(degraded.diagnostics.state, KnowledgeSearchState::Degraded);
    assert_eq!(
        degraded.diagnostics.reason_code,
        KnowledgeReasonCode::SearchDegraded
    );
    let rendered = format!("{degraded:?}");
    assert!(!rendered.contains("invalid.txt"));
    assert!(!rendered.contains(authorization.path().to_string_lossy().as_ref()));
    Ok(())
}

#[tokio::test]
async fn filesystem_unreadable_invalid_and_oversized_files_are_redacted() -> Result<()> {
    let authorization = TempDir::new()?;
    let backend_root = authorization.path().join("docs");
    copy_tree(&fixture_root(), &backend_root)?;
    std::fs::write(backend_root.join("invalid.txt"), [0xff, 0xfe, 0xfd])?;
    std::fs::write(backend_root.join("oversized.md"), vec![b'z'; 65_536 + 1])?;
    let retriever = FilesystemKnowledgeRetriever::new(
        filesystem_descriptor("docs", backend_root)?,
        authorization.path().to_path_buf(),
    )?;
    let result = retriever
        .search(trusted_query(
            authorization.path().to_path_buf(),
            "docs",
            "workspace evidence",
            OffsetDateTime::now_utc() + Duration::minutes(1),
        )?)
        .await?;
    assert!(result
        .hits
        .iter()
        .any(|hit| hit.metadata.as_map()["relative_path"] == "README.md"));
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
            .map(|message| message.as_str()),
        Some("filesystem knowledge scan omitted entries")
    );
    let rendered = format!("{result:?}");
    assert!(!rendered.contains("invalid.txt"));
    assert!(!rendered.contains("oversized.md"));
    assert!(!rendered.contains(authorization.path().to_string_lossy().as_ref()));

    Ok(())
}

#[tokio::test]
async fn filesystem_registration_is_no_io_and_preserves_registry_semantics() -> Result<()> {
    let authorization = TempDir::new()?;
    let backend_root = authorization.path().join("docs");
    copy_tree(&fixture_root(), &backend_root)?;
    let descriptor = filesystem_descriptor("docs", backend_root.clone())?;
    assert_eq!(descriptor.capabilities, filesystem_knowledge_capabilities());
    assert!(descriptor.capabilities.keyword);
    assert!(descriptor.capabilities.fetch);
    assert!(!descriptor.capabilities.vector);
    assert!(!descriptor.capabilities.hybrid);
    assert!(!descriptor.capabilities.metadata_filter);
    let registration =
        filesystem_knowledge_registration(descriptor.clone(), authorization.path().to_path_buf())
            .expect("valid registration");
    let registry = StaticKnowledgeBackendRegistry::new(vec![registration], Vec::new());
    let scope = trusted_scope(authorization.path().to_path_buf(), "docs")?;
    std::fs::rename(&backend_root, authorization.path().join("renamed"))?;
    assert_eq!(registry.list_descriptors(&scope).await?.len(), 1);
    assert!(matches!(
        registry
            .inspect_descriptor(&scope, &KnowledgeBackendId::new("docs")?)
            .await?,
        zen_agent_ports::KnowledgeDescriptorLookup::Found(_)
    ));
    assert!(matches!(
        registry
            .resolve_retriever(&scope, &KnowledgeBackendId::new("docs")?)
            .await?,
        KnowledgeRetrieverLookup::Found(_)
    ));

    let disabled_root = authorization.path().join("disabled");
    std::fs::create_dir_all(&disabled_root)?;
    let mut disabled = filesystem_descriptor("disabled", disabled_root)?;
    disabled.policy.enabled = false;
    let disabled_registration =
        filesystem_knowledge_registration(disabled, authorization.path().to_path_buf())
            .expect("disabled descriptor remains statically valid");
    let disabled_registry =
        StaticKnowledgeBackendRegistry::new(vec![disabled_registration], Vec::new());
    let disabled_scope = trusted_scope(authorization.path().to_path_buf(), "disabled")?;
    assert!(matches!(
        disabled_registry
            .resolve_retriever(&disabled_scope, &KnowledgeBackendId::new("disabled")?)
            .await?,
        KnowledgeRetrieverLookup::NotFound { .. }
    ));

    let duplicate_root = authorization.path().join("duplicate");
    std::fs::create_dir_all(&duplicate_root)?;
    let duplicate_descriptor = filesystem_descriptor("duplicate", duplicate_root)?;
    let first = filesystem_knowledge_registration(
        duplicate_descriptor.clone(),
        authorization.path().to_path_buf(),
    )
    .expect("first duplicate registration");
    let second =
        filesystem_knowledge_registration(duplicate_descriptor, authorization.path().to_path_buf())
            .expect("second duplicate registration");
    let duplicate_registry = StaticKnowledgeBackendRegistry::new(vec![first, second], Vec::new());
    let duplicate_scope = trusted_scope(authorization.path().to_path_buf(), "duplicate")?;
    assert!(matches!(
        duplicate_registry
            .resolve_retriever(&duplicate_scope, &KnowledgeBackendId::new("duplicate")?)
            .await?,
        KnowledgeRetrieverLookup::NotFound { .. }
    ));
    assert_eq!(
        duplicate_registry
            .static_validation_errors(&duplicate_scope)
            .await?
            .len(),
        1
    );

    Ok(())
}

#[test]
fn filesystem_public_boundary_excludes_admin_vector_memory_and_process_surfaces() {
    let knowledge_sources = [
        include_str!("../src/knowledge/filesystem.rs"),
        include_str!("../src/knowledge/filesystem_scan.rs"),
        include_str!("../src/knowledge/filesystem_rank.rs"),
        include_str!("../src/knowledge/registry.rs"),
        include_str!("../src/knowledge/mod.rs"),
    ]
    .join("\n");
    for forbidden in [
        "KnowledgeAdminPort",
        "pub async fn ingest",
        "pub async fn rebuild_index",
        "pub async fn delete_document",
        "MemoryStorePort",
        "MemoryVectorIndexPort",
        "embedding_vector",
        "query_vector",
        "credential_value",
        "std::process::Command",
        "spawn_blocking",
    ] {
        assert!(
            !knowledge_sources.contains(forbidden),
            "forbidden knowledge boundary token: {forbidden}"
        );
    }
    let public_module = include_str!("../src/knowledge/mod.rs");
    assert!(!public_module.contains("pub use filesystem_scan"));
    assert!(!public_module.contains("pub use filesystem_rank"));
    let coordinator = include_str!("../../zen-agent-app/src/knowledge/coordinator.rs");
    assert!(!coordinator.contains("FilesystemKnowledge"));
}

#[cfg(unix)]
fn create_file_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn create_file_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}
