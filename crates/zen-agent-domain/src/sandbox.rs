use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SandboxCapability {
    Network,
    FilesystemRead,
    FilesystemWrite,
    Shell,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxProfile {
    pub name: String,
    pub capabilities: Vec<SandboxCapability>,
}

impl SandboxProfile {
    pub fn no_external_access() -> Self {
        Self {
            name: "NO_EXTERNAL_ACCESS".to_owned(),
            capabilities: Vec::new(),
        }
    }

    pub fn allows(&self, capability: SandboxCapability) -> bool {
        self.capabilities.contains(&capability)
    }
}
