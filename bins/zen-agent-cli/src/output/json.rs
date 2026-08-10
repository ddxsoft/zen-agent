use anyhow::Result;
use serde::Serialize;
use serde_json::{json, Value};

use crate::dispatch::BatchOutcome;
use crate::dispatch::CommandResult;

pub fn success_value(data: Value) -> Value {
    json!({
        "schema_version": 1,
        "ok": true,
        "data": crate::output::error::sanitize_json_value(&data)
    })
}

pub fn error_value(code: &str, message: &str) -> Value {
    json!({
        "schema_version": 1,
        "ok": false,
        "error": {
            "category": "rpc_protocol",
            "code": crate::output::error::sanitize_output_text(code),
            "message": crate::output::error::sanitize_output_text(message)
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

pub fn encode_result(result: &CommandResult) -> Result<Vec<u8>> {
    #[derive(Serialize)]
    struct SuccessEnvelope<'a> {
        schema_version: u8,
        ok: bool,
        data: &'a Value,
    }

    #[derive(Serialize)]
    struct ErrorEnvelope<'a> {
        schema_version: u8,
        ok: bool,
        error: &'a crate::output::CliError,
    }

    let sanitized_data;
    let mut encoded = match result {
        Ok(outcome) => {
            sanitized_data = crate::output::error::sanitize_json_value(&outcome.payload.data);
            serde_json::to_vec(&SuccessEnvelope {
                schema_version: 1,
                ok: true,
                data: &sanitized_data,
            })?
        }
        Err(error) => serde_json::to_vec(&ErrorEnvelope {
            schema_version: 1,
            ok: false,
            error,
        })?,
    };
    encoded.push(b'\n');
    Ok(encoded)
}

pub fn encode_batch(batch: &BatchOutcome) -> Result<Vec<u8>> {
    let items = batch
        .items
        .iter()
        .map(|item| match &item.result {
            Ok(outcome) => json!({
                "input_index": item.input_index,
                "ok": true,
                "data": crate::output::error::sanitize_json_value(&outcome.payload.data),
            }),
            Err(error) => json!({
                "input_index": item.input_index,
                "ok": false,
                "error": error,
            }),
        })
        .collect::<Vec<_>>();
    let data = json!({
        "items": items,
        "summary": batch.summary,
    });
    let value = match &batch.final_error {
        Some(error) => json!({
            "schema_version": 1,
            "ok": false,
            "data": data,
            "error": error,
        }),
        None => json!({
            "schema_version": 1,
            "ok": true,
            "data": data,
        }),
    };
    let mut encoded = serde_json::to_vec(&value)?;
    encoded.push(b'\n');
    Ok(encoded)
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
