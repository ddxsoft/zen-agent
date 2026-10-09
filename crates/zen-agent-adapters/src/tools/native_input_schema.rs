use anyhow::{anyhow, Result};
use serde_json::json;
use zen_agent_domain::ToolInputSchema;

/// The registered schema sent to model providers for native filesystem tools.
pub fn native_tool_input_schema(name: &str) -> Result<ToolInputSchema> {
    let path = json!({"type":"string","minLength":1,"description":"Path relative to the working directory, within authorization_root. Sensitive files and links are blocked."});
    let limit = json!({"type":"integer","minimum":1,"maximum":1000,"default":200,"description":"Returned item limit; legacy calls are clamped to 1..1000. Reaching the limit marks the scan incomplete."});
    let pattern = json!({"type":"string","minLength":1,"maxLength":1024,"description":"Relative glob with * / ? / **, at most 1024 UTF-8 bytes and 64 segments. No absolute path, backslash or parent traversal."});
    let (required, properties) = match name {
        "native.fs.read" => (
            json!(["path"]),
            json!({
                "path":path,"offset_bytes":{"type":"integer","minimum":0,"default":0,"description":"UTF-8 character boundary. Continue at next_offset_bytes from the previous page."},
                "max_bytes":{"type":"integer","minimum":4,"maximum":65536,"default":65536,"description":"Content read budget; final JSON is also capped at 65536 bytes and may return a shorter prefix."},
                "expected_version":{"type":"string","description":"Previous file_version; rejects a changed file before continuation."}
            }),
        ),
        "native.fs.write" => (
            json!(["path", "content"]),
            json!({"path":path,"content":{"type":"string","description":"UTF-8 content, at most 65536 bytes."},"create_dirs":{"type":"boolean","default":false}}),
        ),
        "native.fs.list" => (
            json!(["path"]),
            json!({"path":path,"max_depth":{"type":"integer","minimum":0,"maximum":16,"default":1,"description":"Legacy calls clamp to 16. Unvisited deeper subtrees make the scan incomplete."},"limit":limit}),
        ),
        "native.fs.glob" => {
            let mut path = path;
            path["default"] = json!(".");
            (
                json!(["pattern"]),
                json!({"pattern":pattern,"path":path,"limit":limit}),
            )
        }
        "native.fs.grep" => {
            let mut path = path;
            path["default"] = json!(".");
            let mut include = pattern;
            include["default"] = json!("**/*");
            (
                json!(["query"]),
                json!({
                    "query":{"type":"string","minLength":1,"description":"Nonblank literal query; matching uses complete allowed files even when displayed lines are shortened."},
                    "path":path,"include":include,"case_sensitive":{"type":"boolean","default":true},
                    "context_lines":{"type":"integer","minimum":0,"maximum":3,"default":0,"description":"Lines on each side; legacy calls clamp to 3."},"limit":limit,
                    "max_file_bytes":{"type":"integer","minimum":1024,"maximum":262144,"default":65536,"description":"Legacy calls clamp to 1024..262144. Larger candidates are skipped and mark the scan incomplete."}
                }),
            )
        }
        "native.fs.edit" => (
            json!(["path", "old_text", "new_text"]),
            json!({"path":path,"old_text":{"type":"string"},"new_text":{"type":"string"},"expected_hash":{"type":"string","description":"Expected SHA-256 of complete current content; mismatch rejects mutation."},"create_if_missing":{"type":"boolean","default":false}}),
        ),
        "native.fs.patch" => (
            json!(["patch"]),
            json!({"patch":{"type":"string","description":"Strict structured patch, at most 65536 UTF-8 bytes, 16 files and 128 hunks. Each resulting file is capped at 256 KiB."},"expected_files":{"type":"array","items":{"type":"string"},"default":[],"description":"Optional allowlist of workspace paths the patch may modify."},"apply_mode":{"type":"string","enum":["strict"],"default":"strict","description":"Strict context matching; legacy empty values are treated as strict."}}),
        ),
        _ => return Err(anyhow!("unsupported native input schema")),
    };
    ToolInputSchema::from_json_schema(
        json!({"type":"object","additionalProperties":false,"required":required,"properties":properties}),
    )
}
