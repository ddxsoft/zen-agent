use anyhow::{anyhow, Result};
use serde_json::json;
use zen_agent_domain::ToolInputSchema;

/// The registered schema sent to model providers for native filesystem and Git tools.
pub fn native_tool_input_schema(name: &str) -> Result<ToolInputSchema> {
    if matches!(name, "knowledge.feedback" | "knowledge.usage_report") {
        return zen_agent_domain::knowledge_feedback_input_schema(name);
    }
    if matches!(name, "native.history.search" | "native.history.read") {
        return zen_agent_domain::history_input_schema(name);
    }
    if matches!(
        name,
        "native.web.search" | "native.web.fetch" | "knowledge.search" | "knowledge.fetch"
    ) {
        return Ok(zen_agent_domain::retrieval_input_schema(name)?);
    }
    let path = json!({"type":"string","minLength":1,"description":"Path relative to the working directory, within authorization_root. Sensitive files and links are blocked."});
    let limit = json!({"type":"integer","minimum":1,"maximum":1000,"default":200,"description":"Returned item limit; legacy calls are clamped to 1..1000. Reaching the limit marks the scan incomplete."});
    let pattern = json!({"type":"string","minLength":1,"maxLength":1024,"description":"Relative glob with * / ? / **, at most 1024 UTF-8 bytes and 64 segments. No absolute path, backslash or parent traversal."});
    let git_ref = json!({"type":"string","minLength":1,"maxLength":1024,"description":"HEAD, full 40-character SHA-1 commit ID, or an unambiguous literal branch/tag name; no revision operators, whitespace, controls or leading dash. At most 1024 UTF-8 bytes."});
    let git_path = json!({"type":"string","minLength":1,"maxLength":4096,"description":"Literal repository-relative path, at most 4096 UTF-8 bytes; no traversal, pathspec magic, glob, backslash, absolute path or sensitive file."});
    let git_output = json!({"type":"integer","minimum":1,"maximum":65536,"default":65536,"description":"Maximum final JSON reply bytes, including metadata. Too-small budgets fail explicitly."});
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
        "native.git.status" => (
            json!([]),
            json!({"include_branch":{"type":"boolean","default":true},"max_output_bytes":git_output}),
        ),
        "native.git.log" => {
            let mut git_ref = git_ref;
            git_ref["default"] = json!("HEAD");
            (
                json!([]),
                json!({"max_count":{"type":"integer","minimum":1,"maximum":100,"default":20},"ref_name":git_ref,"max_output_bytes":git_output}),
            )
        }
        "native.git.diff" => (
            json!([]),
            json!({"scope":{"type":"string","enum":["working_tree","staged"],"default":"working_tree"},"pathspecs":{"type":"array","items":git_path,"maxItems":128,"default":[]},"max_output_bytes":git_output}),
        ),
        "native.git.show" => (
            json!(["ref_name"]),
            json!({"ref_name":git_ref,"path":git_path,"max_output_bytes":git_output}),
        ),
        _ => return Err(anyhow!("unsupported native input schema")),
    };
    ToolInputSchema::from_json_schema(
        json!({"type":"object","additionalProperties":false,"required":required,"properties":properties}),
    )
}

/// Builds the model schema for `native.program.output_read`, the bounded,
/// session-scoped slice reader for already-redacted offloaded program output.
pub fn fixed_program_output_read_input_schema() -> Result<ToolInputSchema> {
    ToolInputSchema::from_json_schema(json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["run_id", "stream"],
        "properties": {
            "run_id": {
                "type": "string",
                "minLength": 1,
                "maxLength": 128,
                "pattern": "^[A-Za-z0-9._-]+$",
                "description": "Managed run id whose redacted output artifacts should be read."
            },
            "stream": {
                "type": "string",
                "enum": ["stdout", "stderr"],
                "description": "Captured stream to read."
            },
            "offset_bytes": {
                "type": "integer",
                "minimum": 0,
                "default": 0,
                "description": "Continue at next_offset_bytes from the previous slice."
            },
            "limit_bytes": {
                "type": "integer",
                "minimum": 1,
                "maximum": 32768,
                "default": 32768,
                "description": "Requested slice size; the store clamps to 32 KiB."
            },
            "grep_pattern": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256,
                "description": "Optional literal line filter applied before the byte cap."
            }
        }
    }))
}

/// Builds the model schema for `native.shell.output_read`, the bounded,
/// session-scoped slice reader for redacted `native.shell.run` output artifacts.
pub fn shell_output_read_input_schema() -> Result<ToolInputSchema> {
    ToolInputSchema::from_json_schema(json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["artifact_id", "stream"],
        "properties": {
            "artifact_id": {
                "type": "string",
                "minLength": 7,
                "maxLength": 102,
                "pattern": "^shell_[A-Za-z0-9_-]{1,96}$",
                "description": "Shell output artifact id (`shell_<execution_id>`) whose redacted output should be read."
            },
            "stream": {
                "type": "string",
                "enum": ["stdout", "stderr"],
                "description": "Captured stream to read."
            },
            "offset_bytes": {
                "type": "integer",
                "minimum": 0,
                "default": 0,
                "description": "Continue at next_offset_bytes from the previous slice."
            },
            "limit_bytes": {
                "type": "integer",
                "minimum": 1,
                "maximum": 32768,
                "default": 16384,
                "description": "Requested slice size; the store clamps to 32 KiB."
            },
            "grep_pattern": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256,
                "description": "Optional literal line filter applied before the byte cap."
            }
        }
    }))
}

/// Builds the model schema for `native.shell.run`, the bounded non-interactive
/// local shell runner. Migrated to `from_json_schema` so `timeout_secs` and
/// `wait_secs` carry explicit numeric bounds; the existing string fields keep
/// their historical optional/required shape.
pub fn shell_run_input_schema() -> Result<ToolInputSchema> {
    ToolInputSchema::from_json_schema(json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["command"],
        "properties": {
            "command": {
                "type": "string",
                "description": "Bounded non-interactive shell command to run inside the isolated workspace."
            },
            "repeat_reason": {
                "type": "string",
                "description": "Required when intentionally repeating an identical write command in the same task."
            },
            "workspace_files": {
                "type": "string",
                "description": "Relative workspace files the command may read, shell-quoted for names with spaces; empty string only when no workspace files are needed."
            },
            "cwd_relative": {
                "type": "string",
                "description": "Optional subdirectory inside the authorized workspace; absolute paths, \"..\", backslashes and links are rejected."
            },
            "timeout_secs": {
                "type": "integer",
                "minimum": 1,
                "maximum": 600,
                "description": "Optional wall-clock timeout in seconds (default 120, max 600). Values other than 120 are shown on the approval card and bound into the action digest. wait_secs and timeout_secs above 120 are accepted only for zen-personal native local execution (LocalInteractive/Acp); zen-team and Docker reject them."
            },
            "wait_secs": {
                "type": "integer",
                "minimum": 0,
                "maximum": 60,
                "description": "Optional foreground wait budget in seconds (0..=60). When set, a run that outlives this window is promoted to a background shell handle; 0 promotes immediately. Accepted only for zen-personal native local execution (LocalInteractive/Acp); zen-team and Docker reject it."
            }
        }
    }))
}

/// Maximum handles accepted by one `handle_ids` wait-any poll, shared by the
/// `native.program.poll` / `native.shell.poll` schemas (`maxItems`) and the
/// runtime dispatchers so schema and enforcement cannot drift.
pub const MAX_POLL_BATCH_HANDLES: usize = 4;

/// Builds the model schema for `native.shell.poll`, the bounded waiter over one
/// background shell handle (or up to four via `handle_ids`) promoted by the
/// calling session's `native.shell.run`.
pub fn shell_poll_input_schema() -> Result<ToolInputSchema> {
    ToolInputSchema::from_json_schema(json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "handle_id": {
                "type": "string",
                "minLength": 4,
                "maxLength": 99,
                "pattern": "^sh_[A-Za-z0-9_-]{1,96}$",
                "description": "Background shell handle id returned by a promoted native.shell.run call. Provide exactly one of handle_id or handle_ids."
            },
            "handle_ids": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_POLL_BATCH_HANDLES,
                "uniqueItems": true,
                "items": {
                    "type": "string",
                    "minLength": 4,
                    "maxLength": 99,
                    "pattern": "^sh_[A-Za-z0-9_-]{1,96}$"
                },
                "description": "One to four unique background shell handle ids to wait on; returns as soon as any handle reaches a terminal state. Provide exactly one of handle_id or handle_ids."
            },
            "wait_secs": {
                "type": "integer",
                "minimum": 0,
                "maximum": 30,
                "default": 10,
                "description": "Foreground wait budget in seconds. 0 uses the minimum anti-busy-loop window and may report throttled."
            }
        }
    }))
}

/// Builds the model schema for `native.shell.cancel`, the idempotent graceful
/// interrupt for one background shell handle owned by the calling session.
pub fn shell_cancel_input_schema() -> Result<ToolInputSchema> {
    ToolInputSchema::from_json_schema(json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["handle_id"],
        "properties": {
            "handle_id": {
                "type": "string",
                "minLength": 4,
                "maxLength": 99,
                "pattern": "^sh_[A-Za-z0-9_-]{1,96}$",
                "description": "Background shell handle id to interrupt gracefully."
            },
            "wait_secs": {
                "type": "integer",
                "minimum": 0,
                "maximum": 10,
                "default": 5,
                "description": "Bounded wait in seconds for the terminal result to be recorded before returning; 0 returns promptly with status cancelling."
            }
        }
    }))
}

/// Builds the model schema for `native.program.poll`, the bounded waiter over
/// one managed asynchronous program handle (or up to four via `handle_ids`)
/// owned by the calling session.
pub fn fixed_program_poll_input_schema() -> Result<ToolInputSchema> {
    ToolInputSchema::from_json_schema(json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "handle_id": {
                "type": "string",
                "minLength": 1,
                "maxLength": 128,
                "pattern": "^[A-Za-z0-9_-]+$",
                "description": "Background handle id returned by a promoted native.program.run call. Provide exactly one of handle_id or handle_ids."
            },
            "handle_ids": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_POLL_BATCH_HANDLES,
                "uniqueItems": true,
                "items": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 128,
                    "pattern": "^[A-Za-z0-9_-]+$"
                },
                "description": "Up to four background handle ids to wait on; returns as soon as any handle reaches a terminal state."
            },
            "wait_secs": {
                "type": "integer",
                "minimum": 0,
                "maximum": 30,
                "default": 10,
                "description": "Foreground wait budget in seconds. 0 uses the minimum anti-busy-loop window; values above 30 are clamped."
            }
        }
    }))
}

/// Builds the model schema for `native.program.cancel`, the graceful interrupt
/// for one managed asynchronous program handle owned by the calling session.
pub fn fixed_program_cancel_input_schema() -> Result<ToolInputSchema> {
    ToolInputSchema::from_json_schema(json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["handle_id"],
        "properties": {
            "handle_id": {
                "type": "string",
                "minLength": 1,
                "maxLength": 128,
                "pattern": "^[A-Za-z0-9_-]+$",
                "description": "Background handle id to interrupt gracefully."
            }
        }
    }))
}

/// Builds the model schema for `native.program.run` with dynamic `program_id` allowlist.
pub fn fixed_program_input_schema(program_ids: &[String]) -> Result<ToolInputSchema> {
    ToolInputSchema::from_json_schema(json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["program_id", "argv"],
        "properties": {
            "program_id": {
                "type": "string",
                "enum": program_ids,
                "description": "Identifier of a configured managed local CLI program."
            },
            "argv": {
                "type": "array",
                "minItems": 1,
                "maxItems": 64,
                "items": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 1024
                },
                "description": "Arguments passed after configured prepend_args."
            },
            "timeout_secs": {
                "type": "integer",
                "minimum": 1,
                "description": "Optional per-call wall-clock timeout override, bounded by registration timeout_secs."
            },
            "wait_secs": {
                "type": "integer",
                "minimum": 0,
                "description": "Optional foreground wait budget in seconds, bounded by the effective timeout. Programs whose registration sets async_allowed = true promote to a background handle when the run outlives this window; 0 promotes immediately."
            },
            "stdin": {
                "type": "string",
                "description": "Optional UTF-8 stdin payload, bounded by registration max_stdin_bytes."
            },
            "intent_id": {
                "type": "string",
                "minLength": 1,
                "maxLength": 128,
                "description": "Optional run intent id matching [A-Za-z0-9._:-]. A server-generated intent_<uuid> is used when omitted."
            },
            "repeat_reason": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256,
                "description": "Required when intentionally repeating an identical write command."
            },
            "idempotency_key": {
                "type": "string",
                "minLength": 1,
                "maxLength": 128,
                "description": "Optional idempotency key, accepted only for programs whose registration declares supports_idempotency_key."
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(schema: &ToolInputSchema, input: serde_json::Value) -> bool {
        let raw = schema.raw_json_schema.as_ref().expect("raw json schema");
        let validator = jsonschema::options()
            .should_validate_formats(false)
            .build(raw)
            .expect("validator");
        validator.is_valid(&input)
    }

    #[test]
    fn shell_output_read_schema_rejects_non_shell_artifact_ids_and_extra_fields() {
        let schema = shell_output_read_input_schema().expect("schema");
        let raw = schema.raw_json_schema.as_ref().expect("raw json schema");
        assert_eq!(raw["type"], "object");
        assert_eq!(raw["additionalProperties"], serde_json::json!(false));
        assert_eq!(
            raw["properties"]["artifact_id"]["pattern"],
            "^shell_[A-Za-z0-9_-]{1,96}$"
        );
        assert_eq!(raw["properties"]["limit_bytes"]["maximum"], 32768);
        assert_eq!(raw["properties"]["limit_bytes"]["default"], 16384);
        for bad in ["run_abc", "../x", "shell_", "shell_a.b", "shell_a/b"] {
            assert!(
                !validate(
                    &schema,
                    serde_json::json!({"artifact_id": bad, "stream": "stdout"})
                ),
                "{bad} must be rejected"
            );
        }
        assert!(validate(
            &schema,
            serde_json::json!({"artifact_id": "shell_abc-1_2", "stream": "stderr"})
        ));
        assert!(!validate(
            &schema,
            serde_json::json!({"artifact_id": "shell_abc", "stream": "stdout", "extra": 1})
        ));
        assert!(!validate(
            &schema,
            serde_json::json!({
                "artifact_id": "shell_abc",
                "stream": "stdout",
                "limit_bytes": 32769
            })
        ));
    }

    #[test]
    fn shell_run_input_schema_bounds_timeout_and_wait_secs() {
        let schema = shell_run_input_schema().expect("schema");
        let raw = schema.raw_json_schema.as_ref().expect("raw json schema");
        assert_eq!(raw["type"], "object");
        assert_eq!(raw["additionalProperties"], serde_json::json!(false));
        assert_eq!(raw["required"], serde_json::json!(["command"]));
        for existing in [
            "command",
            "repeat_reason",
            "workspace_files",
            "cwd_relative",
        ] {
            assert_eq!(
                raw["properties"][existing]["type"], "string",
                "{existing} must keep its string property"
            );
        }
        assert_eq!(raw["properties"]["timeout_secs"]["type"], "integer");
        assert_eq!(raw["properties"]["timeout_secs"]["minimum"], 1);
        assert_eq!(raw["properties"]["timeout_secs"]["maximum"], 600);
        assert_eq!(raw["properties"]["wait_secs"]["type"], "integer");
        assert_eq!(raw["properties"]["wait_secs"]["minimum"], 0);
        assert_eq!(raw["properties"]["wait_secs"]["maximum"], 60);
        assert!(validate(
            &schema,
            serde_json::json!({"command": "cargo test", "timeout_secs": 600, "wait_secs": 60})
        ));
        assert!(validate(
            &schema,
            serde_json::json!({"command": "cargo test"})
        ));
        assert!(!validate(
            &schema,
            serde_json::json!({"command": "x", "timeout_secs": 0})
        ));
        assert!(!validate(
            &schema,
            serde_json::json!({"command": "x", "timeout_secs": 601})
        ));
        assert!(!validate(
            &schema,
            serde_json::json!({"command": "x", "wait_secs": 61})
        ));
        assert!(!validate(
            &schema,
            serde_json::json!({"command": "x", "extra": 1})
        ));
        assert!(!validate(&schema, serde_json::json!({})));
    }

    #[test]
    fn shell_poll_input_schema_enforces_handle_pattern_and_wait_bounds() {
        let schema = shell_poll_input_schema().expect("schema");
        let raw = schema.raw_json_schema.as_ref().expect("raw json schema");
        assert_eq!(raw["type"], "object");
        assert_eq!(raw["additionalProperties"], serde_json::json!(false));
        assert_eq!(
            raw["properties"]["handle_id"]["pattern"],
            "^sh_[A-Za-z0-9_-]{1,96}$"
        );
        assert_eq!(
            raw["properties"]["handle_ids"]["items"]["pattern"],
            "^sh_[A-Za-z0-9_-]{1,96}$"
        );
        assert_eq!(raw["properties"]["handle_ids"]["minItems"], 1);
        assert_eq!(raw["properties"]["handle_ids"]["maxItems"], 4);
        assert_eq!(
            raw["properties"]["handle_ids"]["uniqueItems"],
            serde_json::json!(true)
        );
        assert_eq!(raw["properties"]["wait_secs"]["type"], "integer");
        assert_eq!(raw["properties"]["wait_secs"]["minimum"], 0);
        assert_eq!(raw["properties"]["wait_secs"]["maximum"], 30);
        assert_eq!(raw["properties"]["wait_secs"]["default"], 10);
        assert!(validate(
            &schema,
            serde_json::json!({"handle_id": "sh_abc-1_2"})
        ));
        assert!(validate(
            &schema,
            serde_json::json!({"handle_ids": ["sh_a", "sh_b"], "wait_secs": 30})
        ));
        assert!(!validate(
            &schema,
            serde_json::json!({"handle_id": "run_abc"})
        ));
        assert!(!validate(&schema, serde_json::json!({"handle_id": "sh_"})));
        assert!(!validate(
            &schema,
            serde_json::json!({"handle_id": "sh_a.b"})
        ));
        assert!(!validate(&schema, serde_json::json!({"handle_ids": []})));
        assert!(!validate(
            &schema,
            serde_json::json!({"handle_ids": ["sh_a", "sh_a"]})
        ));
        assert!(!validate(
            &schema,
            serde_json::json!({"handle_ids": ["sh_a", "sh_b", "sh_c", "sh_d", "sh_e"]})
        ));
        assert!(!validate(
            &schema,
            serde_json::json!({"handle_id": "sh_a", "wait_secs": 31})
        ));
        assert!(!validate(
            &schema,
            serde_json::json!({"handle_id": "sh_a", "extra": 1})
        ));
    }

    #[test]
    fn shell_cancel_input_schema_requires_handle_id_and_bounds_wait() {
        let schema = shell_cancel_input_schema().expect("schema");
        let raw = schema.raw_json_schema.as_ref().expect("raw json schema");
        assert_eq!(raw["type"], "object");
        assert_eq!(raw["additionalProperties"], serde_json::json!(false));
        assert_eq!(raw["required"], serde_json::json!(["handle_id"]));
        assert_eq!(
            raw["properties"]["handle_id"]["pattern"],
            "^sh_[A-Za-z0-9_-]{1,96}$"
        );
        assert_eq!(raw["properties"]["wait_secs"]["type"], "integer");
        assert_eq!(raw["properties"]["wait_secs"]["minimum"], 0);
        assert_eq!(raw["properties"]["wait_secs"]["maximum"], 10);
        assert_eq!(raw["properties"]["wait_secs"]["default"], 5);
        assert!(validate(
            &schema,
            serde_json::json!({"handle_id": "sh_abc-1_2"})
        ));
        assert!(validate(
            &schema,
            serde_json::json!({"handle_id": "sh_abc", "wait_secs": 10})
        ));
        assert!(!validate(&schema, serde_json::json!({})));
        assert!(!validate(
            &schema,
            serde_json::json!({"handle_id": "run_abc"})
        ));
        assert!(!validate(&schema, serde_json::json!({"handle_id": "sh_"})));
        assert!(!validate(
            &schema,
            serde_json::json!({"handle_id": "sh_abc", "wait_secs": 11})
        ));
        assert!(!validate(
            &schema,
            serde_json::json!({"handle_id": "sh_abc", "extra": 1})
        ));
    }
}
