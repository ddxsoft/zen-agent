use base64::{engine::general_purpose::STANDARD, Engine};
use prost::Message;
use serde::Deserialize;
use serde_json::Value;
use std::{env, fs, path::Path, process::ExitCode};

#[derive(Debug, Deserialize)]
struct LegacyEvent {
    event_kind: String,
    payload: Value,
}
#[derive(Debug, Deserialize)]
struct ContextSignal {
    pressure_state: String,
    current_estimated_input_units: u32,
    context_policy_source: String,
    memory_recall_selected_count: u32,
    reduction_apply_mode: String,
}
#[derive(Debug, Deserialize)]
struct ModelStarted {
    provider: String,
    model: String,
    global_planner_candidate_count: u32,
    global_planner_selected_candidate_count: u32,
    calibration_reason: String,
    calibration_effective_estimated_input_units: u32,
}
#[derive(Debug, Deserialize)]
struct FinalGuard {
    state: String,
    reason: String,
    estimated_input_units: u32,
    hard_input_limit_units: u32,
    provider_call_allowed: bool,
}

#[derive(Clone, PartialEq, Message)]
struct FrozenGetSessionDiagnosticsReply {
    #[prost(string, tag = "9")]
    pressure: String,
    #[prost(uint32, tag = "10")]
    used: u32,
    #[prost(uint32, tag = "11")]
    max: u32,
    #[prost(uint32, tag = "134")]
    before: u32,
    #[prost(uint32, tag = "135")]
    after: u32,
    #[prost(string, tag = "136")]
    mode: String,
    #[prost(string, tag = "137")]
    degraded: String,
}

fn verify_json(path: &Path) -> Result<(), String> {
    let events: Vec<LegacyEvent> =
        serde_json::from_str(&fs::read_to_string(path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if events.len() != 3 {
        return Err("expected three events".into());
    }
    for event in events {
        match event.event_kind.as_str() {
            "ContextSignalEmitted" => {
                let v: ContextSignal =
                    serde_json::from_value(event.payload).map_err(|e| e.to_string())?;
                if (
                    v.pressure_state.as_str(),
                    v.current_estimated_input_units,
                    v.context_policy_source.as_str(),
                    v.memory_recall_selected_count,
                    v.reduction_apply_mode.as_str(),
                ) != ("OK", 640, "release_default", 2, "no_apply")
                {
                    return Err("context signal mismatch".into());
                }
            }
            "ModelCallStarted" => {
                let v: ModelStarted =
                    serde_json::from_value(event.payload).map_err(|e| e.to_string())?;
                if (
                    v.provider.as_str(),
                    v.model.as_str(),
                    v.global_planner_candidate_count,
                    v.global_planner_selected_candidate_count,
                    v.calibration_reason.as_str(),
                    v.calibration_effective_estimated_input_units,
                ) != ("provider-a", "model-a", 5, 3, "release_default", 810)
                {
                    return Err("model start mismatch".into());
                }
            }
            "ContextFinalGuardEvaluated" => {
                let v: FinalGuard =
                    serde_json::from_value(event.payload).map_err(|e| e.to_string())?;
                if (
                    v.state.as_str(),
                    v.reason.as_str(),
                    v.estimated_input_units,
                    v.hard_input_limit_units,
                    v.provider_call_allowed,
                ) != ("safe", "within_hard_limit", 810, 6278, true)
                {
                    return Err("final guard mismatch".into());
                }
            }
            other => return Err(format!("unexpected event {other}")),
        }
    }
    println!("OLD_CONSUMER_JSON_PASS");
    Ok(())
}

fn verify_proto(path: &Path) -> Result<(), String> {
    let encoded = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let bytes = STANDARD.decode(encoded.trim()).map_err(|e| e.to_string())?;
    let v =
        FrozenGetSessionDiagnosticsReply::decode(bytes.as_slice()).map_err(|e| e.to_string())?;
    if (
        v.pressure.as_str(),
        v.used,
        v.max,
        v.before,
        v.after,
        v.mode.as_str(),
        v.degraded.as_str(),
    ) != ("ok", 810, 6278, 810, 810, "no_apply", "")
    {
        return Err("legacy diagnostics mismatch".into());
    }
    println!("OLD_CONSUMER_PROTO_PASS");
    Ok(())
}

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let result = match (args.next().as_deref(), args.next().as_deref()) {
        (Some("json"), Some(path)) => verify_json(Path::new(path)),
        (Some("proto"), Some(path)) => verify_proto(Path::new(path)),
        _ => Err("usage: <json|proto> <fixture>".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
