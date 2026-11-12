//! Canonical team identity resolution. Authentication remains an ingress duty.
use anyhow::{anyhow, ensure, Result};
use std::sync::Arc;
use zen_agent_domain::{ExternalIdentity, TeamUser, UserId};
use zen_agent_ports::TeamIdentityStorePort;

pub struct TeamIdentityService {
    store: Arc<dyn TeamIdentityStorePort>,
}

impl TeamIdentityService {
    pub fn new(store: Arc<dyn TeamIdentityStorePort>) -> Self {
        Self { store }
    }

    /// Call only with an identity obtained from a verified provider/event.
    /// Always query the current member record; do not cache enablement or roles.
    pub async fn resolve_enabled(&self, identity: &ExternalIdentity) -> Result<TeamUser> {
        let user = self
            .store
            .find_user_by_identity(identity.provider(), identity.external_user_id())
            .await?
            .ok_or_else(|| anyhow!("team.identity.unregistered"))?;
        ensure!(user.enabled, "team.user.disabled");
        ensure!(
            user.user_id != UserId::local_single_user(),
            "team.user.reserved_local_identity"
        );
        Ok(user)
    }

    /// Host-only/admin registration; the caller must authorize administration.
    /// Does not create users, enable members, or reassign existing identities.
    pub async fn link_registered(
        &self,
        user_id: &UserId,
        identity: &ExternalIdentity,
    ) -> Result<()> {
        ensure!(
            *user_id != UserId::local_single_user(),
            "team.user.reserved_local_identity"
        );
        ensure!(
            self.store.get_user(user_id).await?.is_some(),
            "team.user.not_found"
        );
        match self
            .store
            .link_identity(user_id, identity.provider(), identity.external_user_id())
            .await
        {
            Ok(()) => Ok(()),
            Err(error) => {
                // The unique INSERT arbitrates concurrent registrations. An
                // existing link to this same user is a successful idempotent retry.
                let linked = self
                    .store
                    .find_user_by_identity(identity.provider(), identity.external_user_id())
                    .await?;
                if linked.is_some_and(|user| user.user_id == *user_id) {
                    Ok(())
                } else {
                    Err(error)
                }
            }
        }
    }
}
