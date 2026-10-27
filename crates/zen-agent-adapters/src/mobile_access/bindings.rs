//! Only operator-selected, digest-bound schemas within a fixed local contract root.
use jsonschema::{Draft, Retrieve, Uri, Validator};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use zen_agent_domain::mobile_access::{AccessError, AccessResult, SchemaDocument, ToolBinding};
use zen_agent_ports::{mobile_access::BindingRegistryPort, McpToolDescriptor};
fn invalid() -> AccessError {
    AccessError::new("invalid_binding", 503, false)
}
fn read(path: &Path) -> AccessResult<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|_| invalid())?;
    if !file.metadata().map_err(|_| invalid())?.is_file() {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    file.take(1048577)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.len() > 1048576 {
        return Err(invalid());
    }
    Ok(bytes)
}
fn local(root: &Path, path: &Path) -> AccessResult<PathBuf> {
    let p = path.canonicalize().map_err(|_| invalid())?;
    if !p.starts_with(root) || !p.is_file() {
        return Err(invalid());
    }
    Ok(p)
}
fn refs(schema: &Value) -> AccessResult<()> {
    if let Some(o) = schema.as_object() {
        if o.get("$schema")
            .is_some_and(|v| v != "https://json-schema.org/draft/2020-12/schema")
        {
            return Err(invalid());
        }
        for key in ["$ref", "$dynamicRef"] {
            if let Some(v) = o.get(key) {
                let s = v.as_str().ok_or_else(invalid)?;
                if s.contains(':')
                    || s.starts_with('/')
                    || s.contains('\\')
                    || s.split('/').any(|p| p == "..")
                {
                    return Err(invalid());
                }
            }
        }
        for key in [
            "$defs",
            "properties",
            "patternProperties",
            "dependentSchemas",
        ] {
            if let Some(map) = o.get(key).and_then(Value::as_object) {
                for s in map.values() {
                    refs(s)?;
                }
            }
        }
        for key in ["allOf", "anyOf", "oneOf", "prefixItems"] {
            if let Some(list) = o.get(key).and_then(Value::as_array) {
                for s in list {
                    refs(s)?;
                }
            }
        }
        for key in [
            "items",
            "contains",
            "not",
            "if",
            "then",
            "else",
            "additionalProperties",
            "unevaluatedProperties",
            "unevaluatedItems",
            "propertyNames",
            "contentSchema",
        ] {
            if let Some(s) = o.get(key) {
                refs(s)?;
            }
        }
    }
    Ok(())
}
#[derive(Clone)]
struct LocalRetriever {
    root: PathBuf,
}
impl Retrieve for LocalRetriever {
    fn retrieve(
        &self,
        uri: &Uri<String>,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        let run = || -> AccessResult<Value> {
            let u = url::Url::parse(uri.as_str()).map_err(|_| invalid())?;
            if u.scheme() != "file" {
                return Err(invalid());
            }
            let p = u.to_file_path().map_err(|_| invalid())?;
            let p = local(&self.root, &p)?;
            let value: Value = serde_json::from_slice(&read(&p)?).map_err(|_| invalid())?;
            refs(&value)?;
            Ok(value)
        };
        run().map_err(|_| "local schema reference rejected".into())
    }
}
struct Loaded {
    binding: ToolBinding,
    input: Value,
    output: Value,
    input_validator: Validator,
    output_validator: Validator,
}
#[derive(Clone)]
pub struct TrustedBindingRegistry {
    bindings: Arc<BTreeMap<String, Loaded>>,
}
fn schema(root: &Path, reference: &SchemaDocument) -> AccessResult<(Value, Validator)> {
    if reference.path.contains(':')
        || Path::new(&reference.path).is_absolute()
        || reference.path.contains('\\')
    {
        return Err(invalid());
    }
    let path = local(root, &root.join(&reference.path))?;
    let bytes = read(&path)?;
    if format!("{:x}", Sha256::digest(&bytes)) != reference.sha256 {
        return Err(invalid());
    }
    let document: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    let selected = document
        .pointer(&reference.pointer)
        .ok_or_else(invalid)?
        .clone();
    refs(&selected)?;
    let uri = url::Url::from_file_path(&path).map_err(|_| invalid())?;
    let validator = jsonschema::options()
        .with_draft(Draft::Draft202012)
        .should_validate_formats(true)
        .with_base_uri(uri.as_str())
        .with_retriever(LocalRetriever {
            root: root.to_owned(),
        })
        .build(&selected)
        .map_err(|_| invalid())?;
    Ok((selected, validator))
}
pub fn load_bindings(path: &Path, contract_root: &Path) -> AccessResult<TrustedBindingRegistry> {
    let root = contract_root.canonicalize().map_err(|_| invalid())?;
    if !root.is_dir() {
        return Err(invalid());
    }
    let rows: Vec<ToolBinding> = serde_json::from_slice(&read(path)?).map_err(|_| invalid())?;
    if rows.is_empty() || rows.len() > 32 {
        return Err(invalid());
    }
    let mut bindings = BTreeMap::new();
    for b in rows {
        if [
            &b.id,
            &b.revision,
            &b.server_id,
            &b.raw_tool_name,
            &b.content_kind,
        ]
        .iter()
        .any(|s| s.trim().is_empty() || s.len() > 128)
            || !(2048..=24576).contains(&b.max_mcp_result_bytes)
            || !(2048..=65536).contains(&b.max_executor_bytes)
            || !b.request_id_pointer.starts_with('/')
            || b.request_id_pointer.len() > 1024
        {
            return Err(invalid());
        }
        for rule in &b.version_assertions {
            if !rule.output_pointer.starts_with('/') || rule.output_pointer.len() > 1024 {
                return Err(invalid());
            }
            if let zen_agent_domain::mobile_access::ExpectedValue::ArgumentPointer { pointer } =
                &rule.expected
            {
                if !pointer.starts_with('/') || pointer.len() > 1024 {
                    return Err(invalid());
                }
            }
        }
        let (input, input_validator) = schema(&root, &b.input_schema)?;
        let (output, output_validator) = schema(&root, &b.output_schema)?;
        if serde_json::to_vec(&input).map_err(|_| invalid())?.len() > 16384 {
            return Err(invalid());
        }
        let id = b.id.clone();
        if bindings
            .insert(
                id,
                Loaded {
                    binding: b,
                    input,
                    output,
                    input_validator,
                    output_validator,
                },
            )
            .is_some()
        {
            return Err(invalid());
        }
    }
    Ok(TrustedBindingRegistry {
        bindings: Arc::new(bindings),
    })
}
impl BindingRegistryPort for TrustedBindingRegistry {
    fn schemas(&self, id: &str) -> AccessResult<(Value, Value)> {
        Ok((
            self.input_schema(id)?.clone(),
            self.output_schema(id)?.clone(),
        ))
    }

    fn get(&self, id: &str) -> AccessResult<Option<ToolBinding>> {
        Ok(self.bindings.get(id).map(|b| b.binding.clone()))
    }
    fn list(&self) -> AccessResult<Vec<ToolBinding>> {
        Ok(self.bindings.values().map(|b| b.binding.clone()).collect())
    }
}
impl TrustedBindingRegistry {
    pub fn input_validator(&self, id: &str) -> AccessResult<&Validator> {
        self.bindings
            .get(id)
            .map(|b| &b.input_validator)
            .ok_or_else(invalid)
    }
    pub fn output_validator(&self, id: &str) -> AccessResult<&Validator> {
        self.bindings
            .get(id)
            .map(|b| &b.output_validator)
            .ok_or_else(invalid)
    }
    pub fn input_schema(&self, id: &str) -> AccessResult<&Value> {
        self.bindings.get(id).map(|b| &b.input).ok_or_else(invalid)
    }
    pub fn output_schema(&self, id: &str) -> AccessResult<&Value> {
        self.bindings.get(id).map(|b| &b.output).ok_or_else(invalid)
    }
    pub fn validate_catalog(
        &self,
        server_id: &str,
        tools: &[McpToolDescriptor],
    ) -> AccessResult<()> {
        let rows: Vec<_> = self
            .bindings
            .values()
            .filter(|b| b.binding.server_id == server_id)
            .collect();
        if rows.is_empty() {
            return Err(invalid());
        }
        let mut names = std::collections::BTreeSet::new();
        if tools.iter().any(|t| !names.insert(&t.name)) {
            return Err(invalid());
        }
        for row in rows {
            let t = tools
                .iter()
                .find(|t| t.name == row.binding.raw_tool_name)
                .ok_or_else(invalid)?;
            if !t.read_only
                || serde_json::from_str::<Value>(&t.input_schema_json).map_err(|_| invalid())?
                    != row.input
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

/// Reuse the same digest-bound offline compiler for trusted output presets.
#[derive(Clone)]
pub struct PinnedSchema {
    value: Value,
    validator: Arc<Validator>,
}
impl PinnedSchema {
    pub fn value(&self) -> &Value {
        &self.value
    }
    pub fn is_valid(&self, value: &Value) -> bool {
        self.validator.is_valid(value)
    }
}
pub fn load_pinned_schema(root: &Path, reference: &SchemaDocument) -> AccessResult<PinnedSchema> {
    let root = root.canonicalize().map_err(|_| invalid())?;
    let mut path = root.clone();
    for component in Path::new(&reference.path).components() {
        if !matches!(component, std::path::Component::Normal(_)) {
            return Err(invalid());
        }
        path.push(component.as_os_str());
        if path.is_symlink() {
            return Err(invalid());
        }
    }
    let (value, validator) = schema(&root, reference)?;
    Ok(PinnedSchema {
        value,
        validator: Arc::new(validator),
    })
}
