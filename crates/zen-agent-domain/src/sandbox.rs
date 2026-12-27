use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SandboxCapability {
    Network,
    FilesystemRead,
    FilesystemWrite,
    Shell,
    LocalProcess,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxProfile {
    pub name: String,
    pub capabilities: Vec<SandboxCapability>,
}

impl SandboxProfile {
    pub fn knowledge_configured() -> Self {
        Self {
            name: "KNOWLEDGE_CONFIGURED".to_owned(),
            capabilities: vec![
                SandboxCapability::FilesystemRead,
                SandboxCapability::Network,
            ],
        }
    }
    pub fn web_retrieval() -> Self {
        Self {
            name: "WEB_RETRIEVAL".to_owned(),
            capabilities: vec![SandboxCapability::Network],
        }
    }
    pub fn no_external_access() -> Self {
        Self {
            name: "NO_EXTERNAL_ACCESS".to_owned(),
            capabilities: Vec::new(),
        }
    }

    pub fn filesystem_read() -> Self {
        Self {
            name: "WORKSPACE_READ".to_owned(),
            capabilities: vec![SandboxCapability::FilesystemRead],
        }
    }

    pub fn filesystem_write() -> Self {
        Self {
            name: "WORKSPACE_WRITE".to_owned(),
            capabilities: vec![
                SandboxCapability::FilesystemRead,
                SandboxCapability::FilesystemWrite,
            ],
        }
    }

    pub fn workspace_shell() -> Self {
        Self {
            name: "WORKSPACE_SHELL".to_owned(),
            capabilities: vec![
                SandboxCapability::FilesystemRead,
                SandboxCapability::FilesystemWrite,
                SandboxCapability::Shell,
            ],
        }
    }

    pub fn local_process() -> Self {
        Self {
            name: "LOCAL_PROCESS".to_owned(),
            capabilities: vec![SandboxCapability::LocalProcess],
        }
    }

    pub fn fixed_program() -> Self {
        Self {
            name: "FIXED_PROGRAM".to_owned(),
            capabilities: vec![
                SandboxCapability::FilesystemRead,
                SandboxCapability::LocalProcess,
            ],
        }
    }

    pub fn external_mutation() -> Self {
        Self {
            name: "EXTERNAL_MUTATION".to_owned(),
            capabilities: vec![SandboxCapability::Network],
        }
    }

    pub fn allows(&self, capability: SandboxCapability) -> bool {
        self.capabilities.contains(&capability)
    }
}
