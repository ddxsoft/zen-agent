//! The single v0.18.0 TUI production path for raw Tool Result output.

pub fn contract_kind(output_json: &str) -> String {
    serde_json::from_str::<serde_json::Value>(output_json)
        .ok()
        .and_then(|value| {
            value
                .get("contract_kind")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

pub fn contract_kind_from_event(value: &serde_json::Value) -> String {
    value
        .get("output_json")
        .and_then(serde_json::Value::as_str)
        .map(contract_kind)
        .unwrap_or_default()
}
