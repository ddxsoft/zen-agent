use std::collections::BTreeMap;

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use zen_agent_domain::{EnvironmentPolicy, SandboxErrorCode, SandboxRuntimeError, SecurityDigest};

use super::{DockerActivationEnvironmentProvider, ResolvedActivationEnvironment};

const EMPTY_PRODUCTION_ENVIRONMENT_IDENTITY: &[u8] =
    b"zen-agent/empty-production-docker-environment/v1";

#[derive(Debug, Clone)]
pub struct EmptyProductionDockerActivationEnvironmentProvider {
    identity: SecurityDigest,
}

impl EmptyProductionDockerActivationEnvironmentProvider {
    pub fn new() -> Self {
        let digest = Sha256::digest(EMPTY_PRODUCTION_ENVIRONMENT_IDENTITY);
        let identity = SecurityDigest::parse(format!("sha256:{digest:x}"))
            .expect("SHA-256 output is a valid security digest");
        Self { identity }
    }
}

impl Default for EmptyProductionDockerActivationEnvironmentProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl DockerActivationEnvironmentProvider for EmptyProductionDockerActivationEnvironmentProvider {
    fn identity_digest(&self) -> &SecurityDigest {
        &self.identity
    }

    async fn resolve(
        &self,
        policy: &EnvironmentPolicy,
        expected_identity: &SecurityDigest,
    ) -> Result<ResolvedActivationEnvironment, SandboxRuntimeError> {
        if expected_identity != &self.identity
            || !policy.variable_names().is_empty()
            || !policy.secret_references().is_empty()
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }

        ResolvedActivationEnvironment::new(policy, BTreeMap::new(), BTreeMap::new(), 1)
    }
}
