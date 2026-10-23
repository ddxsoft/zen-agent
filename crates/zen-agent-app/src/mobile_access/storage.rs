//! Canonical idempotency material and owned immutable context resolution.
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use zen_agent_domain::mobile_access::*;
use zen_agent_ports::mobile_access::AccessStorePort;
fn canonical(value: &Value) -> Value {
    match value {
        Value::Object(o) => {
            let mut keys = o.keys().collect::<Vec<_>>();
            keys.sort();
            let mut result = Map::new();
            for k in keys {
                result.insert(k.clone(), canonical(&o[k]));
            }
            Value::Object(result)
        }
        Value::Array(a) => Value::Array(a.iter().map(canonical).collect()),
        v => v.clone(),
    }
}
pub fn canonical_digest(value: &Value) -> AccessResult<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&canonical(value)).map_err(|_| AccessError::invalid_input())?
        )
    ))
}
pub fn canonical_tool_input_digest(binding: &ToolBinding, args: &Value) -> AccessResult<String> {
    let mut arguments = args.clone();
    if let Some((parent, last)) = binding.request_id_pointer.rsplit_once('/') {
        let key = last.replace("~1", "/").replace("~0", "~");
        if let Some(map) = arguments.pointer_mut(parent).and_then(Value::as_object_mut) {
            map.remove(&key);
        }
    }
    canonical_digest(
        &json!({"binding_id":binding.id,"revision":binding.revision,"input_contract":binding.input_schema.sha256,"output_contract":binding.output_schema.sha256,"arguments":arguments}),
    )
}
#[derive(Debug, Clone)]
pub struct ArtifactContext {
    pub json: String,
    pub digest: String,
}
pub async fn resolve_artifact_context(
    store: &dyn AccessStorePort,
    owner: &OwnerKey,
    refs: &[ArtifactRef],
) -> AccessResult<ArtifactContext> {
    if refs.len() > 8 {
        return Err(AccessError::invalid_input());
    }
    let mut values = Vec::new();
    for reference in refs {
        let a = store
            .get_artifact(owner, &reference.artifact_id)
            .await?
            .ok_or_else(AccessError::not_found)?;
        values.push(json!({"artifact_id":a.id,"tool_binding_id":a.binding_id,"title":a.title,"payload":a.content.payload}));
        if serde_json::to_vec(&values)
            .map_err(|_| AccessError::invalid_result())?
            .len()
            > 65536
        {
            return Err(AccessError::new("context_too_large", 413, false));
        }
    }
    let value = Value::Array(values);
    Ok(ArtifactContext {
        json: value.to_string(),
        digest: canonical_digest(&value)?,
    })
}
