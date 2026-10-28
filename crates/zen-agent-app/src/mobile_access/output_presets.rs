//! One trusted generate/check/store preset, with pinned local inputs and no workflow DSL.
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Component, Path},
    sync::Arc,
};
use zen_agent_adapters::mobile_access::bindings::{load_pinned_schema, PinnedSchema};
use zen_agent_domain::mobile_access::*;
use zen_agent_ports::mobile_access::BindingRegistryPort;
fn invalid() -> AccessError {
    AccessError::new("invalid_output_preset", 503, false)
}
pub(crate) fn hash(raw: &str) -> String {
    format!("{:x}", Sha256::digest(raw.as_bytes()))
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TemplateRef {
    pub path: String,
    pub sha256: String,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourceRole {
    pub role: String,
    pub bindings: Vec<String>,
    pub min: usize,
    pub max: usize,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PresetDescriptor {
    pub id: String,
    pub revision: String,
    pub template: TemplateRef,
    pub draft_schema: SchemaDocument,
    pub document_schema: SchemaDocument,
    pub source_roles: Vec<SourceRole>,
    pub validator_binding: String,
    pub success_pointer: String,
    pub context_digest_pointer: String,
    pub document_digest_pointer: String,
    pub max_context_json_bytes: usize,
    pub max_draft_json_bytes: usize,
    pub max_question_bytes: usize,
    #[serde(default)]
    pub report_projection: Option<zen_agent_domain::document_delivery::ReportProjectionIdentity>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema_version: String,
    presets: Vec<PresetDescriptor>,
}
pub(crate) struct OutputPreset {
    pub descriptor: PresetDescriptor,
    pub template: String,
    pub draft_schema: PinnedSchema,
    pub document_schema: PinnedSchema,
    pub validator: ToolBinding,
    pub digest: String,
}
#[derive(Clone)]
pub struct OutputPresetRegistry {
    presets: Arc<BTreeMap<String, Arc<OutputPreset>>>,
}
impl OutputPresetRegistry {
    pub(crate) fn get(&self, id: &str, revision: &str) -> AccessResult<Arc<OutputPreset>> {
        self.presets
            .get(id)
            .filter(|p| p.descriptor.revision == revision)
            .cloned()
            .ok_or_else(|| AccessError::new("output_preset_not_available", 422, false))
    }
    pub fn public_presets(&self) -> Value {
        json!(self
            .presets
            .values()
            .map(|p| json!({"id":p.descriptor.id,"revision":p.descriptor.revision}))
            .collect::<Vec<_>>())
    }
}
fn local(root: &Path, relative: &str) -> AccessResult<std::path::PathBuf> {
    let mut path = root.to_path_buf();
    for c in Path::new(relative).components() {
        if !matches!(c, Component::Normal(_)) {
            return Err(invalid());
        }
        path.push(c.as_os_str());
        if path.is_symlink() {
            return Err(invalid());
        }
    }
    let path = path.canonicalize().map_err(|_| invalid())?;
    if !path.starts_with(root) || !path.is_file() {
        return Err(invalid());
    }
    Ok(path)
}
pub fn load_output_presets(
    path: &Path,
    root: &Path,
    bindings: &dyn BindingRegistryPort,
) -> AccessResult<OutputPresetRegistry> {
    let root = root.canonicalize().map_err(|_| invalid())?;
    let path = path.canonicalize().map_err(|_| invalid())?;
    if !path.starts_with(&root) {
        return Err(invalid());
    }
    let raw = std::fs::read_to_string(path).map_err(|_| invalid())?;
    if raw.len() > 1048576 {
        return Err(invalid());
    }
    let value = parse_json_strict(&raw)?;
    let config: File = serde_json::from_value(value.clone()).map_err(|_| invalid())?;
    if config.schema_version != "1.0" || config.presets.len() != 1 {
        return Err(invalid());
    }
    let mut result = BTreeMap::new();
    for descriptor in config.presets {
        if descriptor.id.is_empty()
            || descriptor.id.len() > 128
            || descriptor.revision.is_empty()
            || descriptor.revision.len() > 128
            || descriptor.max_context_json_bytes == 0
            || descriptor.max_context_json_bytes > 24576
            || descriptor.max_draft_json_bytes == 0
            || descriptor.max_draft_json_bytes > 16384
            || descriptor.max_question_bytes == 0
            || descriptor.max_question_bytes > 4096
            || descriptor.source_roles.is_empty()
            || descriptor.source_roles.iter().map(|r| r.min).sum::<usize>() < 2
            || descriptor.source_roles.iter().map(|r| r.max).sum::<usize>() > 4
        {
            return Err(invalid());
        }
        let mut roles = HashSet::new();
        let mut ids = HashSet::new();
        for role in &descriptor.source_roles {
            if role.role.is_empty()
                || role.role.len() > 128
                || !roles.insert(&role.role)
                || role.min == 0
                || role.min > role.max
                || role.bindings.is_empty()
            {
                return Err(invalid());
            }
            for id in &role.bindings {
                if !ids.insert(id) || bindings.get(id)?.is_none() {
                    return Err(invalid());
                }
            }
        }
        for pointer in [
            &descriptor.success_pointer,
            &descriptor.context_digest_pointer,
            &descriptor.document_digest_pointer,
        ] {
            if !pointer.starts_with('/') || pointer.len() > 512 {
                return Err(invalid());
            }
        }
        let template = std::fs::read_to_string(local(&root, &descriptor.template.path)?)
            .map_err(|_| invalid())?;
        if template.is_empty()
            || template.len() > 16384
            || hash(&template) != descriptor.template.sha256
        {
            return Err(invalid());
        }
        let draft_schema = load_pinned_schema(&root, &descriptor.draft_schema)?;
        if let Some(projection) = &descriptor.report_projection {
            if projection != &crate::document_delivery::projection::report_projection_identity()
                || draft_schema.value()
                    != &serde_json::from_str::<Value>(
                        crate::document_delivery::projection::REPORT_SCHEMA_JSON,
                    )
                    .map_err(|_| invalid())?
            {
                return Err(invalid());
            }
        }
        let document_schema = load_pinned_schema(&root, &descriptor.document_schema)?;
        let validator = bindings
            .get(&descriptor.validator_binding)?
            .ok_or_else(invalid)?;
        let digest = hash(&json!({"preset":value["presets"][0],"validator":validator}).to_string());
        let id = descriptor.id.clone();
        result.insert(
            id,
            Arc::new(OutputPreset {
                descriptor,
                template,
                draft_schema,
                document_schema,
                validator,
                digest,
            }),
        );
    }
    Ok(OutputPresetRegistry {
        presets: Arc::new(result),
    })
}
