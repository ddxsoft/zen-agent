use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ProviderApiFormat;

pub const PROVIDER_SAFE_TOOL_NAME_ALGORITHM_VERSION: &str = "provider_safe_v1";
const PASSTHROUGH_TOOL_NAME_ALGORITHM_VERSION: &str = "passthrough";
const WIRE_NAME_MAX_BYTES: usize = 64;
const WIRE_NAME_HASH_HEX_BYTES: usize = 12;
const WIRE_NAME_PREFIX_MAX_BYTES: usize = 50;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolNamePolicy {
    #[default]
    Auto,
    ProviderSafeV1,
    Passthrough,
}

impl ToolNamePolicy {
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "auto" => Ok(Self::Auto),
            "provider_safe_v1" => Ok(Self::ProviderSafeV1),
            "passthrough" => Ok(Self::Passthrough),
            other => Err(anyhow!("unknown tool_name_policy: {other}")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::ProviderSafeV1 => "provider_safe_v1",
            Self::Passthrough => "passthrough",
        }
    }

    pub fn resolve(self, api_format: ProviderApiFormat) -> EffectiveToolNamePolicy {
        match self {
            Self::Auto => match api_format {
                ProviderApiFormat::OpenAiCompatible | ProviderApiFormat::AnthropicCompatible => {
                    EffectiveToolNamePolicy::ProviderSafeV1
                }
                ProviderApiFormat::Stub => EffectiveToolNamePolicy::Passthrough,
            },
            Self::ProviderSafeV1 => EffectiveToolNamePolicy::ProviderSafeV1,
            Self::Passthrough => EffectiveToolNamePolicy::Passthrough,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectiveToolNamePolicy {
    ProviderSafeV1,
    Passthrough,
}

impl EffectiveToolNamePolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProviderSafeV1 => PROVIDER_SAFE_TOOL_NAME_ALGORITHM_VERSION,
            Self::Passthrough => PASSTHROUGH_TOOL_NAME_ALGORITHM_VERSION,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolNameMapping {
    pub canonical_name: String,
    pub wire_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolNameProjectionSnapshot {
    policy: EffectiveToolNamePolicy,
    algorithm_version: String,
    mappings: Arc<[ToolNameMapping]>,
    history_mappings: Option<Arc<[ToolNameMapping]>>,
    projection_digest: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolNameResolutionDisposition {
    WireExact,
    CanonicalExact,
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolNameResolution {
    pub canonical_or_raw_name: String,
    pub disposition: ToolNameResolutionDisposition,
}

impl ToolNameProjectionSnapshot {
    pub fn build(policy: EffectiveToolNamePolicy, canonical_names: &[String]) -> Result<Self> {
        Self::build_with_encoder(policy, canonical_names, encode_provider_safe_v1)
    }

    fn build_with_encoder<F>(
        policy: EffectiveToolNamePolicy,
        canonical_names: &[String],
        encoder: F,
    ) -> Result<Self>
    where
        F: Fn(&str) -> String,
    {
        let mut canonical_seen = HashSet::with_capacity(canonical_names.len());
        let mut wire_seen = HashSet::with_capacity(canonical_names.len());
        let mut mappings = Vec::with_capacity(canonical_names.len());

        for canonical_name in canonical_names {
            if canonical_name.is_empty() {
                return Err(projection_error("canonical tool name is empty"));
            }
            if !canonical_seen.insert(canonical_name.clone()) {
                return Err(projection_error(format!(
                    "duplicate canonical tool name: {canonical_name}"
                )));
            }

            let wire_name = match policy {
                EffectiveToolNamePolicy::ProviderSafeV1 => encoder(canonical_name),
                EffectiveToolNamePolicy::Passthrough => canonical_name.clone(),
            };
            if policy == EffectiveToolNamePolicy::ProviderSafeV1
                && !is_valid_provider_safe_wire_name(&wire_name)
            {
                return Err(projection_error(format!(
                    "invalid provider-safe wire tool name: {wire_name}"
                )));
            }
            if !wire_seen.insert(wire_name.clone()) {
                return Err(projection_error(format!(
                    "duplicate wire tool name: {wire_name}"
                )));
            }
            mappings.push(ToolNameMapping {
                canonical_name: canonical_name.clone(),
                wire_name,
            });
        }

        let algorithm_version = policy.as_str().to_owned();
        let projection_digest = compute_projection_digest(&algorithm_version, &mappings);
        Ok(Self {
            policy,
            algorithm_version,
            mappings: mappings.into(),
            history_mappings: None,
            projection_digest,
        })
    }

    pub fn policy(&self) -> EffectiveToolNamePolicy {
        self.policy
    }

    /// Freeze exactly the tools advertised on this request, in provider order.
    /// A second restriction cannot restore a mapping retained only for replay.
    pub fn restrict_to_wire_names(&self, names: &[String]) -> Result<Self> {
        let mut restricted = self.clone();
        restricted
            .history_mappings
            .get_or_insert_with(|| self.mappings.clone());
        if names
            .iter()
            .eq(self.mappings.iter().map(|mapping| &mapping.wire_name))
        {
            return Ok(restricted);
        }
        let mut by_wire = self
            .mappings
            .iter()
            .map(|mapping| (mapping.wire_name.as_str(), mapping))
            .collect::<HashMap<_, _>>();
        let mut mappings = Vec::with_capacity(names.len());
        for name in names {
            let mapping = by_wire
                .remove(name.as_str())
                .ok_or_else(|| projection_error("unknown or duplicate request tool"))?;
            mappings.push(mapping.clone());
        }
        restricted.projection_digest =
            compute_projection_digest(&self.algorithm_version, &mappings);
        restricted.mappings = mappings.into();
        Ok(restricted)
    }

    pub fn wire_for_canonical(&self, canonical_name: &str) -> Option<&str> {
        self.mappings
            .iter()
            .find(|mapping| mapping.canonical_name == canonical_name)
            .map(|mapping| mapping.wire_name.as_str())
    }

    /// Encode prior tools without granting them a place in the current tool catalog.
    pub fn wire_for_history(&self, name: &str) -> String {
        let catalog = self.history_mappings.as_ref().unwrap_or(&self.mappings);
        if let Some(mapping) = catalog
            .iter()
            .find(|mapping| mapping.canonical_name == name)
        {
            return mapping.wire_name.clone();
        }
        if self.policy == EffectiveToolNamePolicy::ProviderSafeV1
            && !is_valid_provider_safe_wire_name(name)
        {
            return encode_provider_safe_v1(name);
        }
        name.to_owned()
    }

    pub fn resolve_returned_name(&self, returned_name: &str) -> ToolNameResolution {
        if let Some(mapping) = self
            .mappings
            .iter()
            .find(|mapping| mapping.wire_name == returned_name)
        {
            return ToolNameResolution {
                canonical_or_raw_name: mapping.canonical_name.clone(),
                disposition: ToolNameResolutionDisposition::WireExact,
            };
        }
        // Canonical lookup remains available on the original catalog only.
        if self.history_mappings.is_none() && self.wire_for_canonical(returned_name).is_some() {
            return ToolNameResolution {
                canonical_or_raw_name: returned_name.to_owned(),
                disposition: ToolNameResolutionDisposition::CanonicalExact,
            };
        }
        ToolNameResolution {
            canonical_or_raw_name: returned_name.to_owned(),
            disposition: ToolNameResolutionDisposition::Unresolved,
        }
    }

    pub fn callable_wire_names(&self) -> Vec<String> {
        self.mappings
            .iter()
            .map(|mapping| mapping.wire_name.clone())
            .collect()
    }

    pub fn callable_canonical_names(&self) -> Vec<String> {
        self.mappings
            .iter()
            .map(|mapping| mapping.canonical_name.clone())
            .collect()
    }

    /// Rejected calls still need paired history. Never let their display label
    /// select a real schema, including one that was dropped from this request.
    pub fn rejected_tool_label(&self, name: &str) -> String {
        if name.trim().is_empty() {
            return String::new();
        }
        let catalog = self.history_mappings.as_ref().unwrap_or(&self.mappings);
        let taken = |label: &str| {
            catalog
                .iter()
                .any(|mapping| mapping.canonical_name == label || mapping.wire_name == label)
        };
        // Known namespace prefixes can still receive exact-name suggestions.
        if name.bytes().all(|byte| byte.is_ascii_alphanumeric())
            && !taken(name)
            && self.mappings.iter().any(|mapping| {
                mapping
                    .wire_name
                    .strip_prefix(name)
                    .is_some_and(|suffix| suffix.starts_with(['.', '_']))
            })
        {
            return name.to_owned();
        }
        let mut label = "unavailable_tool".to_owned();
        while taken(&label) {
            label.push('_');
        }
        label
    }

    pub fn algorithm_version(&self) -> &str {
        &self.algorithm_version
    }

    pub fn projection_digest(&self) -> &str {
        &self.projection_digest
    }
}

fn encode_provider_safe_v1(canonical_name: &str) -> String {
    let mut prefix = String::with_capacity(WIRE_NAME_PREFIX_MAX_BYTES);
    let mut last_was_underscore = false;
    for character in canonical_name.chars() {
        let normalized = if character.is_ascii_alphanumeric() || character == '-' {
            character
        } else {
            '_'
        };
        if normalized == '_' && last_was_underscore {
            continue;
        }
        if prefix.len() == WIRE_NAME_PREFIX_MAX_BYTES {
            break;
        }
        prefix.push(normalized);
        last_was_underscore = normalized == '_';
    }
    let prefix = prefix.trim_matches('_');
    let prefix = if prefix.is_empty() { "tool" } else { prefix };
    let canonical_digest = format!("{:x}", Sha256::digest(canonical_name.as_bytes()));
    format!(
        "{prefix}__{}",
        &canonical_digest[..WIRE_NAME_HASH_HEX_BYTES]
    )
}

fn is_valid_provider_safe_wire_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= WIRE_NAME_MAX_BYTES
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        })
}

fn compute_projection_digest(algorithm_version: &str, mappings: &[ToolNameMapping]) -> String {
    let mut sorted = mappings.iter().collect::<Vec<_>>();
    sorted.sort_by(|left, right| {
        (&left.canonical_name, &left.wire_name).cmp(&(&right.canonical_name, &right.wire_name))
    });
    let mut hasher = Sha256::new();
    hasher.update(algorithm_version.len().to_be_bytes());
    hasher.update(algorithm_version.as_bytes());
    for mapping in sorted {
        hasher.update(mapping.canonical_name.len().to_be_bytes());
        hasher.update(mapping.canonical_name.as_bytes());
        hasher.update(mapping.wire_name.len().to_be_bytes());
        hasher.update(mapping.wire_name.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

fn projection_error(message: impl std::fmt::Display) -> anyhow::Error {
    anyhow!("provider_tool_name_projection_failed: {message}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoder_collision_is_rejected() {
        let names = vec!["one".to_owned(), "two".to_owned()];
        let error = ToolNameProjectionSnapshot::build_with_encoder(
            EffectiveToolNamePolicy::ProviderSafeV1,
            &names,
            |_| "same__000000000000".to_owned(),
        )
        .unwrap_err();

        assert!(error
            .to_string()
            .contains("provider_tool_name_projection_failed: duplicate wire tool name"));
    }
}
