//! Reusable identity revalidation for requests, subscriptions and service-owned work.
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_domain::mobile_access::{AccessError, AccessResult, AuthenticatedPrincipal};
use zen_agent_ports::mobile_access::{IdentityVerifierPort, OwnerStatusPort};
#[derive(Clone)]
pub struct AccessIdentity {
    verifier: Arc<dyn IdentityVerifierPort>,
    members: Arc<dyn OwnerStatusPort>,
}
impl AccessIdentity {
    pub fn new(verifier: Arc<dyn IdentityVerifierPort>, members: Arc<dyn OwnerStatusPort>) -> Self {
        Self { verifier, members }
    }
    pub async fn authenticate(&self, bearer: &str) -> AccessResult<AuthenticatedPrincipal> {
        let principal = self.verifier.verify_bearer(bearer).await?;
        self.check(&principal).await?;
        Ok(principal)
    }
    pub async fn check(&self, principal: &AuthenticatedPrincipal) -> AccessResult<()> {
        if principal.valid_until <= OffsetDateTime::now_utc() {
            return Err(AccessError::new("invalid_token", 401, false));
        }
        if !self.members.is_enabled(&principal.owner).await? {
            return Err(AccessError::new("member_disabled", 403, false));
        }
        Ok(())
    }
}
