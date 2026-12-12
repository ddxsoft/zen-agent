//! Contracts for the bounded parallel-research pilot. These do not grant execution
//! authority; the persisted root, plan, and live lease remain authoritative.
use serde::{Deserialize, Serialize};

/// Immutable restrictions approved in W2. Provider is always Tavily for the pilot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DelegatedResearchScope {
    pub web_config_digest: String,
    pub research_digest: String,
    pub include_domains: Vec<String>,
    pub exclude_domains: Vec<String>,
    pub allow_advanced: bool,
}

impl DelegatedResearchScope {
    pub fn normalized(mut self) -> anyhow::Result<Self> {
        anyhow::ensure!(
            !self.allow_advanced
                && [&self.web_config_digest, &self.research_digest]
                    .into_iter().all(|s| !s.trim().is_empty() && s.len() <= 256),
            "subagent.invalid_research_scope"
        );
        self.include_domains = crate::web_retrieval::normalize_domains(&self.include_domains)?;
        self.exclude_domains = crate::web_retrieval::normalize_domains(&self.exclude_domains)?;
        Ok(self)
    }
    pub fn permits_domain(&self, domain: &str) -> bool {
        let Ok(host) = crate::normalize_retrieval_domain(domain) else { return false };
        !self.exclude_domains.iter().any(|d| crate::domain_matches(&host, d))
            && (self.include_domains.is_empty()
                || self.include_domains.iter().any(|d| crate::domain_matches(&host, d)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchBudget {
    pub model_steps: u32,
    pub web_units: u32,
    pub search_batches: u32,
    pub extract_batches: u32,
    pub continuations: u32,
}

impl ResearchBudget {
    pub const MAX_CHILDREN: u32 = 2;
    pub const PARENT: Self = Self {
        model_steps: 8,
        web_units: 2,
        search_batches: 1,
        extract_batches: 1,
        continuations: 0,
    };
    pub const CHILD: Self = Self {
        model_steps: 6,
        web_units: 3,
        search_batches: 1,
        extract_batches: 1,
        continuations: 2,
    };
    pub const ROOT: Self = Self {
        model_steps: 20,
        web_units: 8,
        search_batches: 3,
        extract_batches: 3,
        continuations: 4,
    };

    pub const fn dimensions(self) -> [(&'static str, u32); 5] {
        [
            ("model_steps", self.model_steps),
            ("web_units", self.web_units),
            ("search_batches", self.search_batches),
            ("extract_batches", self.extract_batches),
            ("continuations", self.continuations),
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DelegationRootState {
    Open,
    Sealed,
    Merging,
    Closed,
}

impl DelegationRootState {
    pub const fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Open, Self::Sealed | Self::Closed)
                | (Self::Sealed, Self::Merging | Self::Closed)
                | (Self::Merging, Self::Closed)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DelegatedCredentialState {
    Active,
    Revoked,
    Expired,
}

impl DelegatedCredentialState {
    pub const fn can_transition_to(self, next: Self) -> bool {
        matches!((self, next), (Self::Active, Self::Revoked | Self::Expired))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResumeRequestState {
    Pending,
    Started,
    Completed,
    Failed,
    Canceled,
}

impl ResumeRequestState {
    /// Transition check only; STARTED -> PENDING also requires a live durable
    /// retry decision proving no ambiguous dispatch or committed delivery.
    pub const fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Pending, Self::Started | Self::Canceled)
                | (Self::Started, Self::Pending | Self::Completed | Self::Failed | Self::Canceled)
        )
    }
}
