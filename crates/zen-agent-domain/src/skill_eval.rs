use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::credential_redaction::redact_credential_text;

pub const SKILL_EVAL_SCHEMA_VERSION: &str = "zen.skill.eval/v1";
pub const MAX_SKILL_EVAL_FAILURE_REASON_BYTES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillEvalMode {
    ContractOnly,
    Predictions,
    LiveModel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillEvalModelIdentity {
    pub provider: String,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillEvalSkillSummary {
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_sha256: Option<String>,
    pub scan_verdict: String,
    pub budget_posture: String,
    pub estimated_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SkillEvalAssertion {
    Equals {
        pointer: String,
        expected: Value,
    },
    Contains {
        pointer: String,
        expected: Value,
    },
    NotEquals {
        pointer: String,
        forbidden: Value,
    },
    Exists {
        pointer: String,
    },
    Absent {
        pointer: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkillEvalCaseInput {
    pub name: String,
    pub input: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assertions: Vec<SkillEvalAssertion>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillEvalAssertionOutcome {
    pub assertions_passed: u32,
    pub assertions_failed: u32,
    pub failure_reasons: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillEvalCaseResult {
    pub name: String,
    pub passed: bool,
    pub input_schema_valid: bool,
    pub output_schema_valid: bool,
    pub assertions_passed: u32,
    pub assertions_failed: u32,
    #[serde(default)]
    pub failure_reasons: Vec<String>,
    pub latency_ms: u64,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillEvalSummary {
    pub total_cases: u64,
    pub passed_cases: u64,
    pub failed_cases: u64,
    pub schema_valid_cases: u64,
    pub assertion_passed_cases: u64,
    pub pass_rate_bps: u32,
    pub total_tokens: u64,
    pub total_latency_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillEvalBaselineDiff {
    pub regressed_cases: Vec<String>,
    pub fixed_cases: Vec<String>,
    #[serde(default)]
    pub added_cases: Vec<String>,
    #[serde(default)]
    pub missing_cases: Vec<String>,
    pub pass_rate_delta_bps: i64,
    pub token_delta: i64,
    pub latency_delta_ms: i64,
    pub manifest_changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillEvalReport {
    pub schema_version: String,
    pub generated_at: String,
    pub mode: SkillEvalMode,
    pub skill: SkillEvalSkillSummary,
    pub model: Option<SkillEvalModelIdentity>,
    pub summary: SkillEvalSummary,
    /// Digest of the evaluated cases, including any live case limit.
    #[serde(default)]
    pub dataset_sha256: String,
    #[serde(default)]
    pub case_sha256: BTreeMap<String, String>,
    pub cases: Vec<SkillEvalCaseResult>,
    pub baseline_diff: Option<SkillEvalBaselineDiff>,
}

impl SkillEvalReport {
    pub fn summarize_cases(cases: &[SkillEvalCaseResult]) -> SkillEvalSummary {
        let total_cases = cases.len() as u64;
        let passed_cases = cases.iter().filter(|case| case.passed).count() as u64;
        let schema_valid_cases = cases
            .iter()
            .filter(|case| case.input_schema_valid && case.output_schema_valid)
            .count() as u64;
        let assertion_passed_cases = cases
            .iter()
            .filter(|case| case.assertions_failed == 0)
            .count() as u64;
        let pass_rate_bps = if total_cases == 0 {
            0
        } else {
            ((passed_cases.saturating_mul(10_000)) / total_cases) as u32
        };
        SkillEvalSummary {
            total_cases,
            passed_cases,
            failed_cases: total_cases - passed_cases,
            schema_valid_cases,
            assertion_passed_cases,
            pass_rate_bps,
            total_tokens: cases
                .iter()
                .fold(0u64, |total, case| total.saturating_add(case.total_tokens)),
            total_latency_ms: cases
                .iter()
                .fold(0u64, |total, case| total.saturating_add(case.latency_ms)),
        }
    }
}

pub fn evaluate_case_assertions(
    output: &Value,
    assertions: &[SkillEvalAssertion],
) -> SkillEvalAssertionOutcome {
    let mut outcome = SkillEvalAssertionOutcome::default();
    for assertion in assertions {
        match evaluate_assertion(output, assertion) {
            Ok(()) => outcome.assertions_passed += 1,
            Err(reason) => {
                outcome.assertions_failed += 1;
                outcome
                    .failure_reasons
                    .push(sanitize_failure_reason(&reason));
            }
        }
    }
    outcome
}

fn evaluate_assertion(output: &Value, assertion: &SkillEvalAssertion) -> Result<(), String> {
    match assertion {
        SkillEvalAssertion::Equals { pointer, expected } => {
            let Some(actual) = resolve_json_pointer(output, pointer) else {
                return Err(format!(
                    "equals assertion failed at {pointer}: path missing, expected {}",
                    compact_json(expected)
                ));
            };
            if actual == expected {
                Ok(())
            } else {
                Err(format!(
                    "equals assertion failed at {pointer}: expected {}",
                    compact_json(expected)
                ))
            }
        }
        SkillEvalAssertion::Contains { pointer, expected } => {
            let Some(actual) = resolve_json_pointer(output, pointer) else {
                return Err(format!(
                    "contains assertion failed at {pointer}: path missing, expected {}",
                    compact_json(expected)
                ));
            };
            let matched = match (actual, expected) {
                (Value::Array(items), expected) => items.contains(expected),
                (Value::String(haystack), Value::String(needle)) => {
                    haystack.contains(needle.as_str())
                }
                _ => false,
            };
            if matched {
                Ok(())
            } else {
                Err(format!(
                    "contains assertion failed at {pointer}: expected {}",
                    compact_json(expected)
                ))
            }
        }
        SkillEvalAssertion::NotEquals { pointer, forbidden } => {
            match resolve_json_pointer(output, pointer) {
                Some(actual) if actual == forbidden => Err(format!(
                    "not_equals assertion failed at {pointer}: forbidden {}",
                    compact_json(forbidden)
                )),
                _ => Ok(()),
            }
        }
        SkillEvalAssertion::Exists { pointer } => {
            if resolve_json_pointer(output, pointer).is_some() {
                Ok(())
            } else {
                Err(format!("exists assertion failed at {pointer}: path missing"))
            }
        }
        SkillEvalAssertion::Absent { pointer } => {
            if resolve_json_pointer(output, pointer).is_none() {
                Ok(())
            } else {
                Err(format!("absent assertion failed at {pointer}: path present"))
            }
        }
    }
}

fn compact_json(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "<unserializable>".to_owned())
}

fn resolve_json_pointer<'a>(document: &'a Value, pointer: &str) -> Option<&'a Value> {
    if pointer.is_empty() {
        return Some(document);
    }
    let mut current = document;
    for raw_token in pointer.strip_prefix('/')?.split('/') {
        let token = raw_token.replace("~1", "/").replace("~0", "~");
        current = match current {
            Value::Object(map) => map.get(&token)?,
            Value::Array(items) => {
                if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }
                if token.len() > 1 && token.starts_with('0') {
                    return None;
                }
                items.get(token.parse::<usize>().ok()?)?
            }
            _ => return None,
        };
    }
    Some(current)
}

pub fn sanitize_failure_reason(raw: &str) -> String {
    let redacted = redact_credential_text(raw);
    if redacted.len() <= MAX_SKILL_EVAL_FAILURE_REASON_BYTES {
        return redacted;
    }
    let mut bounded = String::new();
    for character in redacted.chars() {
        if bounded.len() + character.len_utf8() > MAX_SKILL_EVAL_FAILURE_REASON_BYTES {
            break;
        }
        bounded.push(character);
    }
    bounded
}

pub fn compare_eval_baseline(
    baseline: &SkillEvalReport,
    current: &SkillEvalReport,
) -> SkillEvalBaselineDiff {
    let baseline_cases: BTreeMap<&str, bool> = baseline
        .cases
        .iter()
        .map(|case| (case.name.as_str(), case.passed))
        .collect();
    let current_cases: BTreeMap<&str, bool> = current
        .cases
        .iter()
        .map(|case| (case.name.as_str(), case.passed))
        .collect();
    let mut regressed_cases = Vec::new();
    let mut fixed_cases = Vec::new();
    for (name, baseline_passed) in &baseline_cases {
        let Some(current_passed) = current_cases.get(name) else {
            continue;
        };
        if *baseline_passed && !*current_passed {
            regressed_cases.push((*name).to_owned());
        } else if !*baseline_passed && *current_passed {
            fixed_cases.push((*name).to_owned());
        }
    }
    SkillEvalBaselineDiff {
        added_cases: current_cases
            .keys()
            .filter(|name| !baseline_cases.contains_key(**name))
            .map(|name| (*name).to_owned())
            .collect(),
        missing_cases: baseline_cases
            .keys()
            .filter(|name| !current_cases.contains_key(**name))
            .map(|name| (*name).to_owned())
            .collect(),
        regressed_cases,
        fixed_cases,
        pass_rate_delta_bps: i64::from(current.summary.pass_rate_bps)
            - i64::from(baseline.summary.pass_rate_bps),
        token_delta: signed_usage_delta(current.summary.total_tokens, baseline.summary.total_tokens),
        latency_delta_ms: signed_usage_delta(
            current.summary.total_latency_ms,
            baseline.summary.total_latency_ms,
        ),
        manifest_changed: baseline.skill.manifest_sha256 != current.skill.manifest_sha256,
    }
}

fn signed_usage_delta(current: u64, baseline: u64) -> i64 {
    (i128::from(current) - i128::from(baseline))
        .clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

pub fn extract_strict_json_object(text: &str) -> Result<Value, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("model output is empty".to_owned());
    }
    if trimmed.starts_with('{') {
        let value: Value = serde_json::from_str(trimmed)
            .map_err(|_| "model output is not valid JSON".to_owned())?;
        return match value {
            Value::Object(_) => Ok(value),
            _ => Err("model output must be a JSON object".to_owned()),
        };
    }
    let mut blocks = Vec::new();
    let mut current: Option<Vec<&str>> = None;
    for line in trimmed.lines() {
        let line_trimmed = line.trim();
        if let Some(lines) = current.as_mut() {
            if line_trimmed == "```" {
                blocks.push(lines.join("\n"));
                current = None;
            } else {
                lines.push(line);
            }
            continue;
        }
        if let Some(info) = line_trimmed.strip_prefix("```") {
            let language = info.trim();
            if language.is_empty() || language.eq_ignore_ascii_case("json") {
                current = Some(Vec::new());
            }
        }
    }
    if current.is_some() {
        return Err("unterminated fenced JSON block".to_owned());
    }
    if blocks.len() != 1 {
        return Err("expected a single fenced JSON block".to_owned());
    }
    let value: Value = serde_json::from_str(blocks[0].trim())
        .map_err(|_| "fenced block is not valid JSON".to_owned())?;
    match value {
        Value::Object(_) => Ok(value),
        _ => Err("fenced block must contain a JSON object".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn evaluate_assertions_checks_equals_contains_not_equals_exists_absent() {
        let output = json!({
            "status": "reviewed",
            "unchecked": ["item_one", "item_two"],
            "summary": "ready to publish",
            "recommendation": "forbidden_action",
            "nested": { "count": 2 }
        });
        let assertions = vec![
            SkillEvalAssertion::Equals {
                pointer: "/status".to_owned(),
                expected: json!("reviewed"),
            },
            SkillEvalAssertion::Contains {
                pointer: "/unchecked".to_owned(),
                expected: json!("item_one"),
            },
            SkillEvalAssertion::NotEquals {
                pointer: "/recommendation".to_owned(),
                forbidden: json!("forbidden_action"),
            },
            SkillEvalAssertion::Exists {
                pointer: "/nested/count".to_owned(),
            },
            SkillEvalAssertion::Absent {
                pointer: "/nested/missing".to_owned(),
            },
            SkillEvalAssertion::Equals {
                pointer: "/status".to_owned(),
                expected: json!("approved"),
            },
            SkillEvalAssertion::Contains {
                pointer: "/summary".to_owned(),
                expected: json!("unsafe"),
            },
            SkillEvalAssertion::NotEquals {
                pointer: "/status".to_owned(),
                forbidden: json!("reviewed"),
            },
            SkillEvalAssertion::Exists {
                pointer: "/nested/missing".to_owned(),
            },
            SkillEvalAssertion::Absent {
                pointer: "/status".to_owned(),
            },
        ];

        let outcome = evaluate_case_assertions(&output, &assertions);

        assert_eq!(outcome.assertions_passed, 4);
        assert_eq!(outcome.assertions_failed, 6);
        assert_eq!(outcome.failure_reasons.len(), 6);

        let secret_outcome = evaluate_case_assertions(
            &json!({ "status": "safe" }),
            &[
                SkillEvalAssertion::Equals {
                    pointer: "/status".to_owned(),
                    expected: json!("sk-supersecret123"),
                },
                SkillEvalAssertion::Equals {
                    pointer: "/status".to_owned(),
                    expected: json!("z".repeat(2048)),
                },
            ],
        );
        assert_eq!(secret_outcome.assertions_failed, 2);
        let secret_reason = &secret_outcome.failure_reasons[0];
        assert!(secret_reason.contains("[REDACTED]"), "{secret_reason}");
        assert!(!secret_reason.contains("sk-supersecret123"));
        for reason in &secret_outcome.failure_reasons {
            assert!(
                reason.len() <= MAX_SKILL_EVAL_FAILURE_REASON_BYTES,
                "len={} reason={reason}",
                reason.len()
            );
        }
    }

    #[test]
    fn json_pointer_rejects_non_canonical_array_indices() {
        let output = json!({ "items": ["a", "b"] });
        let outcome = evaluate_case_assertions(
            &output,
            &[
                SkillEvalAssertion::Exists {
                    pointer: "/items/+0".to_owned(),
                },
                SkillEvalAssertion::Exists {
                    pointer: "/items/01".to_owned(),
                },
                SkillEvalAssertion::Equals {
                    pointer: "/items/1".to_owned(),
                    expected: json!("b"),
                },
            ],
        );
        assert_eq!(outcome.assertions_passed, 1);
        assert_eq!(outcome.assertions_failed, 2);
    }

    #[test]
    fn compare_against_baseline_detects_regressed_and_fixed_cases() {
        let baseline = fixture_report(
            "sha256:baseline",
            &[("c1", true), ("c2", false)],
            5_000,
            100,
        );
        let current = fixture_report("sha256:current", &[("c1", false), ("c2", true)], 5_000, 160);

        let diff = compare_eval_baseline(&baseline, &current);

        assert_eq!(diff.regressed_cases, vec!["c1".to_owned()]);
        assert_eq!(diff.fixed_cases, vec!["c2".to_owned()]);
        assert!(diff.manifest_changed);
        assert_eq!(diff.pass_rate_delta_bps, 0);
        assert_eq!(diff.token_delta, 60);

        let unchanged_manifest = fixture_report(
            "sha256:baseline",
            &[("c1", true), ("c2", false)],
            5_000,
            100,
        );
        let unchanged = compare_eval_baseline(&baseline, &unchanged_manifest);
        assert!(!unchanged.manifest_changed);
        assert!(unchanged.regressed_cases.is_empty());
        assert!(unchanged.fixed_cases.is_empty());
    }

    #[test]
    fn baseline_usage_deltas_preserve_direction_for_large_metrics() {
        let baseline = fixture_report("sha256:same", &[("c1", true)], 10_000, 0);
        let mut current = baseline.clone();
        current.summary.total_tokens = u64::MAX;
        current.summary.total_latency_ms = u64::MAX;
        let diff = compare_eval_baseline(&baseline, &current);
        assert_eq!(diff.token_delta, i64::MAX);
        assert_eq!(diff.latency_delta_ms, i64::MAX);

        let diff = compare_eval_baseline(&current, &baseline);
        assert_eq!(diff.token_delta, i64::MIN);
        assert_eq!(diff.latency_delta_ms, i64::MIN);
    }

    fn fixture_report(
        manifest: &str,
        cases: &[(&str, bool)],
        pass_rate_bps: u32,
        total_tokens: u64,
    ) -> SkillEvalReport {
        let passed_cases = cases.iter().filter(|(_, passed)| *passed).count() as u64;
        let total_cases = cases.len() as u64;
        SkillEvalReport {
            schema_version: SKILL_EVAL_SCHEMA_VERSION.to_owned(),
            generated_at: "2026-12-17T00:00:00Z".to_owned(),
            dataset_sha256: String::new(),
            case_sha256: BTreeMap::new(),
            mode: SkillEvalMode::ContractOnly,
            skill: SkillEvalSkillSummary {
                name: "sample-skill".to_owned(),
                version: "1.0.0".to_owned(),
                manifest_sha256: Some(manifest.to_owned()),
                scan_verdict: "Allow".to_owned(),
                budget_posture: "WithinLimit".to_owned(),
                estimated_tokens: 640,
            },
            model: None,
            summary: SkillEvalSummary {
                total_cases,
                passed_cases,
                failed_cases: total_cases - passed_cases,
                schema_valid_cases: total_cases,
                assertion_passed_cases: passed_cases,
                pass_rate_bps,
                total_tokens,
                total_latency_ms: 0,
            },
            cases: cases
                .iter()
                .map(|(name, passed)| SkillEvalCaseResult {
                    name: (*name).to_owned(),
                    passed: *passed,
                    input_schema_valid: true,
                    output_schema_valid: true,
                    assertions_passed: if *passed { 1 } else { 0 },
                    assertions_failed: if *passed { 0 } else { 1 },
                    failure_reasons: if *passed {
                        vec![]
                    } else {
                        vec!["failed".to_owned()]
                    },
                    latency_ms: 0,
                    total_tokens: 0,
                })
                .collect(),
            baseline_diff: None,
        }
    }
}
