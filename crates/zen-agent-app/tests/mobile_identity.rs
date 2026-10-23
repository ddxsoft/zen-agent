use async_trait::async_trait;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use time::{Duration, OffsetDateTime};
use zen_agent_app::mobile_access::identity::AccessIdentity;
use zen_agent_domain::mobile_access::*;
use zen_agent_ports::mobile_access::{IdentityVerifierPort, OwnerStatusPort};
struct Verifier {
    expired: bool,
}
#[async_trait]
impl IdentityVerifierPort for Verifier {
    async fn verify_bearer(&self, _: &str) -> AccessResult<AuthenticatedPrincipal> {
        Ok(AuthenticatedPrincipal {
            owner: OwnerKey::new("https://issuer.fixture", "a", "instance-a")?,
            valid_until: OffsetDateTime::now_utc()
                + Duration::seconds(if self.expired { -1 } else { 60 }),
        })
    }
}
struct Members(Arc<AtomicBool>);
#[async_trait]
impl OwnerStatusPort for Members {
    async fn is_enabled(&self, _: &OwnerKey) -> AccessResult<bool> {
        Ok(self.0.load(Ordering::SeqCst))
    }
}
#[tokio::test]
async fn authenticated_identity_is_rechecked_for_expiry_and_disable() {
    let enabled = Arc::new(AtomicBool::new(true));
    let identity = AccessIdentity::new(
        Arc::new(Verifier { expired: false }),
        Arc::new(Members(enabled.clone())),
    );
    let p = identity.authenticate("test-token").await.unwrap();
    assert_eq!(p.owner.instance_id(), "instance-a");
    enabled.store(false, Ordering::SeqCst);
    assert_eq!(identity.check(&p).await.unwrap_err().status, 403);
    let identity = AccessIdentity::new(
        Arc::new(Verifier { expired: true }),
        Arc::new(Members(Arc::new(AtomicBool::new(true)))),
    );
    assert_eq!(
        identity
            .authenticate("test-token")
            .await
            .unwrap_err()
            .status,
        401
    );
}
