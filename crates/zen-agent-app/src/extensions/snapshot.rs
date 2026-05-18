#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewaySnapshot {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSnapshot {
    pub name: String,
    pub description: String,
    pub allowed_rpcs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillSnapshot {
    pub name: String,
    pub description: String,
    pub context_titles: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionsCatalogSnapshot {
    pub gateways: Vec<GatewaySnapshot>,
    pub plugins: Vec<PluginSnapshot>,
    pub skills: Vec<SkillSnapshot>,
}
