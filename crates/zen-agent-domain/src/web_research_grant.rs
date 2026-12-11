use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    domain_matches, invalid_argument, normalize_retrieval_domain, RetrievalError, SessionId,
    UserId, WorkspaceId,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebResearchScope {
    pub workspace_id: WorkspaceId,
    pub session_id: SessionId,
    pub owner_id: UserId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WebResearchGrantLimits {
    pub credit_cap: u32,
    pub call_cap: u32,
    pub ttl_minutes: u32,
    pub include_domains: Vec<String>,
    pub exclude_domains: Vec<String>,
    pub allow_advanced: bool,
}

impl Default for WebResearchGrantLimits {
    fn default() -> Self {
        Self {
            credit_cap: 10,
            call_cap: 30,
            ttl_minutes: 30,
            include_domains: Vec::new(),
            exclude_domains: Vec::new(),
            allow_advanced: false,
        }
    }
}

impl WebResearchGrantLimits {
    pub fn normalized(mut self) -> Result<Self, RetrievalError> {
        if !(1..=20).contains(&self.credit_cap)
            || !(1..=50).contains(&self.call_cap)
            || !(5..=120).contains(&self.ttl_minutes)
        {
            return Err(invalid_argument());
        }
        self.include_domains = crate::web_retrieval::normalize_domains(&self.include_domains)?;
        self.exclude_domains = crate::web_retrieval::normalize_domains(&self.exclude_domains)?;
        Ok(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebResearchGrantStatus {
    Active,
    Revoked,
    Expired,
    Exhausted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebResearchGrant {
    pub grant_id: Uuid,
    #[serde(flatten)]
    pub scope: WebResearchScope,
    pub created_by: UserId,
    pub authorization_revision: u64,
    pub ledger_revision: u64,
    pub status: WebResearchGrantStatus,
    pub credit_cap: u32,
    pub credits_used: u32,
    pub call_cap: u32,
    pub calls_used: u32,
    pub include_domains: Vec<String>,
    pub exclude_domains: Vec<String>,
    pub allow_advanced: bool,
    pub expires_at: OffsetDateTime,
    pub config_digest: String,
    pub policy_revision: String,
}

impl WebResearchGrant {
    pub fn new(
        scope: WebResearchScope,
        limits: WebResearchGrantLimits,
        authorization_revision: u64,
        config_digest: &str,
        policy_revision: &str,
        now: OffsetDateTime,
    ) -> Result<Self, RetrievalError> {
        let limits = limits.normalized()?;
        if scope.workspace_id.0.trim().is_empty()
            || scope.workspace_id.0.len() > 256
            || authorization_revision == 0
            || !valid_binding_field(config_digest)
            || !valid_binding_field(policy_revision)
        {
            return Err(invalid_argument());
        }
        let expires_at = now
            .checked_add(Duration::minutes(limits.ttl_minutes.into()))
            .ok_or_else(invalid_argument)?;
        Ok(Self {
            grant_id: Uuid::new_v4(),
            created_by: scope.owner_id.clone(),
            scope,
            authorization_revision,
            ledger_revision: 0,
            status: WebResearchGrantStatus::Active,
            credit_cap: limits.credit_cap,
            credits_used: 0,
            call_cap: limits.call_cap,
            calls_used: 0,
            include_domains: limits.include_domains,
            exclude_domains: limits.exclude_domains,
            allow_advanced: limits.allow_advanced,
            expires_at,
            config_digest: config_digest.to_owned(),
            policy_revision: policy_revision.to_owned(),
        })
    }

    pub fn effective_status(&self, now: OffsetDateTime) -> WebResearchGrantStatus {
        match self.status {
            WebResearchGrantStatus::Revoked => WebResearchGrantStatus::Revoked,
            _ if self.expires_at <= now => WebResearchGrantStatus::Expired,
            status => status,
        }
    }

    pub fn check_active(&self, now: OffsetDateTime) -> Result<(), RetrievalError> {
        match self.effective_status(now) {
            WebResearchGrantStatus::Active => Ok(()),
            WebResearchGrantStatus::Revoked => Err(RetrievalError::new("web.grant_revoked")),
            WebResearchGrantStatus::Expired => Err(RetrievalError::new("web.grant_expired")),
            WebResearchGrantStatus::Exhausted => {
                Err(RetrievalError::new("web.grant_exhausted_calls"))
            }
        }
    }

    pub fn allows_host(&self, host: &str) -> bool {
        let Ok(host) = normalize_retrieval_domain(host) else {
            return false;
        };
        !self
            .exclude_domains
            .iter()
            .any(|domain| domain_matches(&host, domain))
            && (self.include_domains.is_empty()
                || self
                    .include_domains
                    .iter()
                    .any(|domain| domain_matches(&host, domain)))
    }
}

fn valid_binding_field(field: &str) -> bool {
    !field.is_empty()
        && field.len() <= 256
        && field.trim() == field
        && !field.chars().any(char::is_control)
}
