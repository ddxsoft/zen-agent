use std::sync::Arc;

use zen_agent_ports::{
    ExperienceRecordStorePort, LearningIntentStorePort, ProfileFactStorePort,
    SkillCandidateStorePort, SkillRegistryStorePort,
};

#[derive(Clone)]
pub(crate) struct LearningServiceDeps {
    pub experiences: Arc<dyn ExperienceRecordStorePort + Send + Sync>,
    pub learning_intents: Arc<dyn LearningIntentStorePort + Send + Sync>,
    pub profiles: Arc<dyn ProfileFactStorePort>,
    pub skill_candidates: Arc<dyn SkillCandidateStorePort>,
    pub skill_registry: Arc<dyn SkillRegistryStorePort>,
}

#[derive(Clone)]
pub(crate) struct LearningService {
    deps: LearningServiceDeps,
}

impl LearningService {
    pub(crate) fn new(deps: LearningServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "learning"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.experiences,
            &self.deps.learning_intents,
            &self.deps.profiles,
            &self.deps.skill_candidates,
            &self.deps.skill_registry,
        );
        5
    }
}
