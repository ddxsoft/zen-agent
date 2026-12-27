//! Dependencies of the private session modules used by the history fixtures.
//! These fixtures never submit prompts or delegate research. Keep those
//! authority-bearing values uninhabited while using the real grant checks.
pub(crate) mod app {
    pub(crate) mod core_types {
        pub(crate) type PreparedPromptSubmit = std::convert::Infallible;
    }
}

#[path = "../../src/retrieval/budget.rs"]
mod budget;
#[path = "../../src/retrieval/research_grant.rs"]
pub(crate) mod research_grant;

pub(crate) mod retrieval {
    pub(crate) use super::research_grant;

    pub(crate) mod guard {
        pub use zen_agent_app::retrieval_test_support::RetrievalContentGuard;
    }

    pub(crate) mod research_run {
        pub(crate) type DelegatedResearch = std::convert::Infallible;
    }

    pub(crate) mod research_evidence {
        pub(crate) type VisibleEvidence = std::collections::BTreeMap<String, String>;
    }
}
