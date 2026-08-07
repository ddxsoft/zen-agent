use anyhow::Result;
use serde_json::{json, Value};

pub fn success_value(data: Value) -> Value {
    json!({
        "ok": true,
        "data": data
    })
}

pub fn error_value(code: &str, message: &str) -> Value {
    json!({
        "ok": false,
        "error": {
            "code": code,
            "message": message
        }
    })
}

pub fn success_envelope(data: Value) -> Result<String> {
    Ok(format!(
        "{}\n",
        serde_json::to_string_pretty(&success_value(data))?
    ))
}

pub fn error_envelope(code: &str, message: &str) -> Result<String> {
    Ok(format!(
        "{}\n",
        serde_json::to_string_pretty(&error_value(code, message))?
    ))
}

pub fn terminal_value(terminal: &crate::CliTerminalOutput) -> Value {
    serde_json::to_value(terminal).unwrap_or_else(|_| {
        json!({
            "category": "unknown",
            "message": "model call failed",
            "partial_output_preserved": false,
            "recovery_path": ""
        })
    })
}

