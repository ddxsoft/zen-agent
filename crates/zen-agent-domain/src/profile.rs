use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{ExperienceRecordId, UserId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProfileFactId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfileFactKind {
    Preference,
    Risk,
    Workspace,
}

impl ProfileFactKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Preference => "PREFERENCE",
            Self::Risk => "RISK",
            Self::Workspace => "WORKSPACE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfileFactScope {
    User,
    Workspace,
}

impl ProfileFactScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "USER",
            Self::Workspace => "WORKSPACE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfileFactState {
    Candidate,
    Active,
    Disabled,
    Reset,
}

impl ProfileFactState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Candidate => "CANDIDATE",
            Self::Active => "ACTIVE",
            Self::Disabled => "DISABLED",
            Self::Reset => "RESET",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileFact {
    pub profile_fact_id: ProfileFactId,
    #[serde(default = "UserId::local_single_user")]
    pub owner_id: UserId,
    pub profile_key: String,
    pub workspace_id: Option<String>,
    pub kind: ProfileFactKind,
    pub scope: ProfileFactScope,
    pub state: ProfileFactState,
    pub value: String,
    pub explanation: String,
    pub confidence: u8,
    pub stable_evidence_count: u32,
    pub source_experience_ids: Vec<ExperienceRecordId>,
    pub disabled_reason: Option<String>,
    pub reset_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl ProfileFact {
    pub fn validate(&self) -> Result<()> {
        if self.profile_key.trim().is_empty() {
            return Err(anyhow!("profile_key must not be empty"));
        }
        if self.value.trim().is_empty() {
            return Err(anyhow!("profile value must not be empty"));
        }
        if self.explanation.trim().is_empty() {
            return Err(anyhow!("profile explanation must not be empty"));
        }
        if self.confidence > 100 {
            return Err(anyhow!("profile confidence must be <= 100"));
        }
        if self.scope == ProfileFactScope::User && self.workspace_id.is_some() {
            return Err(anyhow!("USER profile fact must not carry workspace_id"));
        }
        if self.scope == ProfileFactScope::Workspace && self.workspace_id.is_none() {
            return Err(anyhow!("WORKSPACE profile fact must carry workspace_id"));
        }
        if self.stable_evidence_count == 0 {
            return Err(anyhow!("profile fact requires source evidence"));
        }
        if self.source_experience_ids.is_empty() {
            return Err(anyhow!("profile fact requires source experience ids"));
        }
        Ok(())
    }
}
