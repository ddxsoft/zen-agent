#![allow(dead_code)]
use anyhow::Result;
use async_trait::async_trait;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex,
};
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{
    filesystem_knowledge_capabilities, FilesystemKnowledgeRetriever, KnowledgeBackendRegistration,
    SqliteRuntimeStateStore, StaticKnowledgeBackendChecker, StaticKnowledgeBackendRegistry,
};
use zen_agent_app::retrieval_test_support::KnowledgeToolHarness;
use zen_agent_app::{
    KnowledgeCoordinator, KnowledgeHitPolicy, KnowledgeHitPolicyDecision,
    KnowledgeOperatorCatalogInput, KnowledgeTrustTier, RuntimeKnowledgeDeps,
    RuntimeKnowledgeOperatorDeps, RuntimeTestBuilder, ZenAgentApp,
};
use zen_agent_domain::*;
use zen_agent_ports::*;

pub struct CountingRetriever {
    pub inner: Arc<dyn KnowledgeRetrieverPort>,
    pub searches: AtomicUsize,
    pub fetches: AtomicUsize,
    pub queries: Mutex<Vec<KnowledgeQuery>>,
}
#[async_trait]
impl KnowledgeRetrieverPort for CountingRetriever {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        self.inner.capabilities().await
    }
    async fn search(&self, query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        self.searches.fetch_add(1, Ordering::SeqCst);
        self.queries.lock().unwrap().push(query.clone());
        self.inner.search(query).await
    }
    async fn fetch(&self, reference: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        self.inner.fetch(reference).await
    }
}
pub struct MutableRegistry(pub Mutex<Arc<StaticKnowledgeBackendRegistry>>);
#[async_trait]
impl KnowledgeBackendRegistryPort for MutableRegistry {
    async fn list_descriptors(
        &self,
        s: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        let r = self.0.lock().unwrap().clone();
        r.list_descriptors(s).await
    }
    async fn inspect_descriptor(
        &self,
        s: &KnowledgeRequestScope,
        id: &KnowledgeBackendId,
    ) -> Result<KnowledgeDescriptorLookup> {
        let r = self.0.lock().unwrap().clone();
        r.inspect_descriptor(s, id).await
    }
    async fn resolve_workspace_descriptors(
        &self,
        s: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        let r = self.0.lock().unwrap().clone();
        r.resolve_workspace_descriptors(s).await
    }
    async fn resolve_retriever(
        &self,
        s: &KnowledgeRequestScope,
        id: &KnowledgeBackendId,
    ) -> Result<KnowledgeRetrieverLookup> {
        let r = self.0.lock().unwrap().clone();
        r.resolve_retriever(s, id).await
    }
    async fn static_validation_errors(
        &self,
        s: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeStaticValidationError>> {
        let r = self.0.lock().unwrap().clone();
        r.static_validation_errors(s).await
    }
}
struct AllowHits(Arc<AtomicBool>);
impl KnowledgeHitPolicy for AllowHits {
    fn authorize_reference(
        &self,
        d: &KnowledgeBackendDescriptor,
        _: &KnowledgeReference,
    ) -> KnowledgeHitPolicyDecision {
        if !self.0.load(Ordering::SeqCst) || d.trust_policy_id.is_some() {
            KnowledgeHitPolicyDecision::Block {
                reason_code: KnowledgeReasonCode::BackendTrustBlocked,
            }
        } else {
            KnowledgeHitPolicyDecision::Allow {
                trust_tier: KnowledgeTrustTier::Reviewed,
            }
        }
    }
    fn evaluate(
        &self,
        d: &KnowledgeBackendDescriptor,
        _: &KnowledgeHit,
    ) -> KnowledgeHitPolicyDecision {
        if d.trust_policy_id.is_some() {
            KnowledgeHitPolicyDecision::Block {
                reason_code: KnowledgeReasonCode::BackendTrustBlocked,
            }
        } else {
            KnowledgeHitPolicyDecision::Allow {
                trust_tier: KnowledgeTrustTier::Reviewed,
            }
        }
    }
}
pub struct RetrievalFixture {
    pub trust_allowed: Arc<AtomicBool>,
    pub temp: tempfile::TempDir,
    pub app: ZenAgentApp,
    pub harness: KnowledgeToolHarness,
    pub a: ToolExecutionContext,
    pub b: ToolExecutionContext,
    pub registry: Arc<MutableRegistry>,
    pub retriever: Arc<CountingRetriever>,
    pub descriptor: KnowledgeBackendDescriptor,
}
impl RetrievalFixture {
    pub async fn filesystem() -> Result<Self> {
        let temp = tempfile::TempDir::new()?;
        let root = temp.path().to_path_buf();
        std::fs::create_dir(root.join("docs"))?;
        std::fs::write(
            root.join("docs/guide.md"),
            "# Guide\n知识库 agent 使用指南\n",
        )?;
        std::fs::write(
            root.join("docs/other.md"),
            "# Other\n知 识 库 agents 使用说明\n",
        )?;
        let descriptor = KnowledgeBackendDescriptor::new(
            KnowledgeBackendId::new("docs")?,
            KnowledgeTitle::new("docs")?,
            KnowledgeAdapterKind::new("filesystem")?,
            KnowledgeBackendPolicy::default(),
            KnowledgeBackendLocation::FilesystemRoot(root.join("docs")),
            KnowledgeBackendSourceScope::Workspace,
            vec![],
            None,
            KnowledgeBackendAccessPolicy {
                allow_network: false,
                allow_local_process: false,
            },
            filesystem_knowledge_capabilities(),
        )?;
        let retriever = Arc::new(CountingRetriever {
            inner: Arc::new(FilesystemKnowledgeRetriever::new(
                descriptor.clone(),
                root.clone(),
            )?),
            searches: AtomicUsize::new(0),
            fetches: AtomicUsize::new(0),
            queries: Mutex::new(vec![]),
        });
        let registry = Arc::new(MutableRegistry(Mutex::new(Arc::new(
            StaticKnowledgeBackendRegistry::new(
                vec![KnowledgeBackendRegistration {
                    descriptor: descriptor.clone(),
                    retriever: retriever.clone(),
                }],
                vec![],
            ),
        ))));
        let trust_allowed = Arc::new(AtomicBool::new(true));
        let coordinator = Arc::new(KnowledgeCoordinator::new(
            registry.clone(),
            Arc::new(AllowHits(trust_allowed.clone())),
        ));
        let deps = RuntimeKnowledgeDeps::new(
            registry.clone(),
            coordinator,
            [
                KnowledgeBackendId::new("docs")?,
                KnowledgeBackendId::new("remote")?,
            ],
        )?
        .with_operator_deps(RuntimeKnowledgeOperatorDeps {
            checker: Arc::new(StaticKnowledgeBackendChecker::empty()),
            check_store: Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?),
            catalog: Arc::new(KnowledgeOperatorCatalogInput::default()),
            workspace_id: WorkspaceId("operator-workspace".into()),
            authorization_root: root.parent().unwrap().to_path_buf(),
        })?;
        assert!(deps.operator_configured());
        let app = RuntimeTestBuilder::sqlite()
            .with_workspace_root(root.clone())
            .with_knowledge_deps(deps)
            .build_app()
            .await?;
        let mut contexts = vec![];
        for _ in 0..2 {
            let s = app.session().start_session().await?;
            contexts.push(ToolExecutionContext {
                workspace_id: s.workspace_id,
                session_id: s.session_id,
                task_id: uuid::Uuid::new_v4().to_string(),
                authorization_root: s.authorization_root,
                working_directory: s.working_directory,
                sandbox_profile: SandboxProfile::filesystem_read(),
            });
        }
        let harness = KnowledgeToolHarness::new(&app);
        Ok(Self {
            trust_allowed,
            temp,
            app,
            harness,
            a: contexts.remove(0),
            b: contexts.remove(0),
            registry,
            retriever,
            descriptor,
        })
    }
    pub fn replace(&self, descriptors: Vec<KnowledgeBackendDescriptor>) {
        *self.registry.0.lock().unwrap() = Arc::new(StaticKnowledgeBackendRegistry::new(
            descriptors
                .into_iter()
                .map(|descriptor| KnowledgeBackendRegistration {
                    descriptor,
                    retriever: self.retriever.clone(),
                })
                .collect(),
            vec![],
        ));
    }
    pub fn deadline() -> OffsetDateTime {
        OffsetDateTime::now_utc() + Duration::seconds(30)
    }
    pub fn searches(&self) -> usize {
        self.retriever.searches.load(Ordering::SeqCst)
    }
    pub fn fetches(&self) -> usize {
        self.retriever.fetches.load(Ordering::SeqCst)
    }
}
