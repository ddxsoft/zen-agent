use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_domain::SandboxProfile;
use zen_agent_ports::SandboxProfileCatalogPort;

#[derive(Debug, Default, Clone)]
pub struct StaticSandboxProfileCatalog;

impl StaticSandboxProfileCatalog {
    pub fn standard() -> Self {
        Self
    }

    #[deprecated(note = "use StaticSandboxProfileCatalog::standard()")]
    pub fn for_p4_m4() -> Self {
        Self::standard()
    }
}

#[async_trait]
impl SandboxProfileCatalogPort for StaticSandboxProfileCatalog {
    async fn get_sandbox_profile(&self, name: &str) -> Result<SandboxProfile> {
        match name {
            "KNOWLEDGE_CONFIGURED" => Ok(SandboxProfile::knowledge_configured()),
            "WEB_RETRIEVAL" => Ok(SandboxProfile::web_retrieval()),
            "NO_EXTERNAL_ACCESS" => Ok(SandboxProfile::no_external_access()),
            "WORKSPACE_READ" => Ok(SandboxProfile::filesystem_read()),
            "WORKSPACE_WRITE" => Ok(SandboxProfile::filesystem_write()),
            "WORKSPACE_SHELL" => Ok(SandboxProfile::workspace_shell()),
            "LOCAL_PROCESS" => Ok(SandboxProfile::local_process()),
            "FIXED_PROGRAM" => Ok(SandboxProfile::fixed_program()),
            other => Err(anyhow!("unknown sandbox profile: {other}")),
        }
    }
}
