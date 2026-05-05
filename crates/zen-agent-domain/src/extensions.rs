use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExtensionAccessMode {
    GatewayIngress,
    ControlPlaneGrpc,
    PromptContext,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayDescriptor {
    pub name: String,
    pub description: String,
    pub access_mode: ExtensionAccessMode,
    pub may_be_runtime_owner: bool,
}

impl GatewayDescriptor {
    pub fn session_prompt_ingress(
        name: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            access_mode: ExtensionAccessMode::GatewayIngress,
            may_be_runtime_owner: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDescriptor {
    pub name: String,
    pub description: String,
    pub access_mode: ExtensionAccessMode,
    pub allowed_rpcs: Vec<String>,
    pub may_be_runtime_owner: bool,
}

impl PluginDescriptor {
    pub fn control_plane_consumer(
        name: impl Into<String>,
        allowed_rpcs: Vec<String>,
    ) -> Self {
        Self {
            name: name.into(),
            description: "Plugin consumes zen-agent through public control-plane RPCs.".to_owned(),
            access_mode: ExtensionAccessMode::ControlPlaneGrpc,
            allowed_rpcs,
            may_be_runtime_owner: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillContextBlock {
    pub title: String,
    pub content: String,
}

impl SkillContextBlock {
    pub fn new(title: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            content: content.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillDescriptor {
    pub name: String,
    pub description: String,
    pub access_mode: ExtensionAccessMode,
    pub context_blocks: Vec<SkillContextBlock>,
    pub may_be_runtime_owner: bool,
}

impl SkillDescriptor {
    pub fn static_context(
        name: impl Into<String>,
        description: impl Into<String>,
        context_blocks: Vec<SkillContextBlock>,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            access_mode: ExtensionAccessMode::PromptContext,
            context_blocks,
            may_be_runtime_owner: false,
        }
    }
}
