//! Development-set diagnostics only. Frozen holdout labels are never used here.
use anyhow::Result;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::{
    filesystem_knowledge_capabilities, FilesystemKnowledgeRetriever, SqliteRuntimeStateStore,
};
use zen_agent_domain::*;
use zen_agent_ports::{
    HistoryStorePort, KnowledgeRetrieverPort, RuntimeEventStorePort, SessionStorePort,
};

#[tokio::test]
async fn development_file_and_history_queries_use_original_sources() -> Result<()> {
    let corpus: Value = serde_json::from_str(include_str!(
        "../../zen-agent-app/tests/fixtures/v0223_retrieval/dev.json"
    ))?;
    let root = tempfile::tempdir()?;
    let docs = root.path().join("docs");
    std::fs::create_dir(&docs)?;
    let store = SqliteRuntimeStateStore::connect(&format!(
        "sqlite://{}",
        root.path().join("dev.sqlite").display()
    ))
    .await?;
    let session = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::UNIX_EPOCH;
    store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: session.clone(),
            workspace_id: "dev".into(),
            authorization_root: root.path().into(),
            working_directory: root.path().into(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let mut names = BTreeMap::new();
    for doc in corpus["documents"].as_array().unwrap() {
        let name = doc["id"].as_str().unwrap();
        let content = doc["content"].as_str().unwrap();
        match doc["source_kind"].as_str().unwrap() {
            "file" => std::fs::write(
                docs.join(format!("{name}.md")),
                format!(
                    "# {}\n\n{}",
                    doc["title"].as_str().unwrap(),
                    content.replace('\n', "\n\n")
                ),
            )?,
            "history" => {
                let digest = Sha256::digest(name.as_bytes());
                let id = RuntimeEventId(Uuid::from_bytes(digest[..16].try_into()?));
                names.insert(id.0, name.to_owned());
                store
                    .append_event(RuntimeEventRecord {
                        event_id: id,
                        session_id: session.clone(),
                        sequence_no: 0,
                        event_kind: RuntimeEventKind::UserPromptSubmitted,
                        payload_json: json!({"prompt_text":content}).to_string(),
                        recorded_at: now,
                    })
                    .await?;
            }
            _ => {}
        }
    }
    while store.project_page(100).await?.has_more {}
    let backend = KnowledgeBackendId::new("dev-files")?;
    let files = FilesystemKnowledgeRetriever::new(
        KnowledgeBackendDescriptor::new(
            backend.clone(),
            KnowledgeTitle::new("Development fixtures")?,
            KnowledgeAdapterKind::new("filesystem")?,
            KnowledgeBackendPolicy {
                enabled: true,
                required: false,
                prompt_retrieval: KnowledgePromptRetrievalPolicy::Disabled,
            },
            KnowledgeBackendLocation::FilesystemRoot(docs),
            KnowledgeBackendSourceScope::Workspace,
            vec![],
            None,
            KnowledgeBackendAccessPolicy {
                allow_network: false,
                allow_local_process: false,
            },
            filesystem_knowledge_capabilities(),
        )?,
        root.path().into(),
    )?;
    let scope = HistoryAccessScope {
        owner: RetrievalOwner {
            user_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            workspace_id: "dev".into(),
            session_id: session.clone(),
            task_id: "dev".into(),
            turn_id: "dev".into(),
            authorization_digest: "dev-only".into(),
        },
        allowed_session_ids: vec![session],
    };
    let mut results = Vec::new();
    for case in corpus["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["source_kind"] != "memory")
    {
        let text = case["query"].as_str().unwrap();
        let ranked: Vec<String> = if case["source_kind"] == "file" {
            let response = files
                .search(KnowledgeQuery::new(
                    KnowledgeRequestScope::from_trusted_context(
                        WorkspaceId("dev".into()),
                        root.path().into(),
                        None,
                        KnowledgeRequestOrigin::Operator,
                        [backend.clone()],
                    )?,
                    KnowledgeQueryText::new(text)?,
                    vec![backend.clone()],
                    vec![],
                    KnowledgeMetadata::empty(),
                    5,
                    16384,
                    OffsetDateTime::now_utc() + Duration::seconds(10),
                )?)
                .await?;
            response
                .hits
                .iter()
                .map(|h| {
                    h.metadata.as_map()["relative_path"]
                        .trim_end_matches(".md")
                        .to_owned()
                })
                .collect()
        } else {
            let request: HistorySearch = serde_json::from_value(json!({"query":text,"limit":5}))?;
            store
                .search(&scope, &request)
                .await?
                .hits
                .iter()
                .map(|h| names[&h.anchor.event_id.0].clone())
                .collect()
        };
        let relevant: BTreeSet<_> = case["relevance"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        let hit = ranked.iter().any(|id| relevant.contains(id));
        results.push(json!({"case_id":case["case_id"],"source_kind":case["source_kind"],"query":text,"query_terms":retrieval_query_fragments(text),"ranked":ranked,"hit_at_5":hit}));
    }
    assert_eq!(results.len(), 60);
    let report = json!({"split":"dev","query_revision":RETRIEVAL_QUERY_REVISION,"results":results});
    if let Some(output) = std::env::var_os("ZEN_V0223_QUERY_DEV_OUTPUT") {
        std::fs::write(output, serde_json::to_vec_pretty(&report)?)?;
    }
    for kind in ["file", "history"] {
        let rows: Vec<_> = report["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["source_kind"] == kind)
            .collect();
        println!(
            "dev {kind}: {}/{} Hit@5 (diagnostic, no holdout tuning)",
            rows.iter().filter(|r| r["hit_at_5"] == true).count(),
            rows.len()
        );
    }
    Ok(())
}
