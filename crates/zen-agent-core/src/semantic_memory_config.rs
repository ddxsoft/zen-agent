use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SemanticMemoryConfig {
    pub enabled: bool,
    pub artifact_dir: PathBuf,
    pub identity_manifest: PathBuf,
    pub rebuild_nonce: u64,
}
impl SemanticMemoryConfig {
    pub fn validate(&self) -> Result<()> {
        for path in [&self.artifact_dir, &self.identity_manifest] {
            let value = path.to_string_lossy();
            ensure!(
                !self.enabled || !value.trim().is_empty(),
                "semantic.configuration_invalid"
            );
            ensure!(
                !value.contains("://")
                    && !value.starts_with("\\\\")
                    && !value.starts_with("//")
                    && !value.chars().any(char::is_control),
                "semantic.configuration_invalid"
            );
        }
        Ok(())
    }
}
impl<'de> Deserialize<'de> for SemanticMemoryConfig {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> std::result::Result<Self, D::Error> {
        #[derive(Default, Deserialize)]
        #[serde(default, deny_unknown_fields)]
        struct Fields {
            enabled: bool,
            artifact_dir: PathBuf,
            identity_manifest: PathBuf,
            rebuild_nonce: u64,
        }
        let fields = Fields::deserialize(de)?;
        let config = Self {
            enabled: fields.enabled,
            artifact_dir: fields.artifact_dir,
            identity_manifest: fields.identity_manifest,
            rebuild_nonce: fields.rebuild_nonce,
        };
        config.validate().map_err(serde::de::Error::custom)?;
        Ok(config)
    }
}
