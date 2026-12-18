use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};

use jsonschema::{Retrieve, Uri, Validator};
use serde_json::Value;
use sha2::{Digest, Sha256};
use zen_agent_domain::skill_render::{
    project_skill_authoring_render, skill_context_blocks_with_references, SkillIndexEntry,
};
use zen_agent_domain::SkillAuthoringBudgetPosture;
use zen_agent_domain::{
    compare_eval_baseline, evaluate_case_assertions, sanitize_failure_reason, SkillEvalAssertion,
    SkillEvalCaseInput, SkillEvalCaseResult, SkillEvalMode, SkillEvalModelIdentity, SkillEvalReport,
    SkillEvalSkillSummary, SkillPackageDescriptor, SkillPackageFormat, SkillPackageScanVerdict,
    SKILL_EVAL_SCHEMA_VERSION,
};

use crate::extensions::skill_catalog_io::{
    is_symlink_or_reparse_point, read_verified_skill_file, SkillIoError,
};
use crate::FilesystemSkillCatalog;

pub const MAX_SKILL_EVAL_SCHEMA_BYTES: u64 = 65_536;
pub const MAX_SKILL_EVAL_DATASET_BYTES: u64 = 1024 * 1024;
pub const MAX_SKILL_EVAL_PREDICTIONS_BYTES: u64 = 1024 * 1024;
pub const MAX_SKILL_EVAL_BASELINE_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_SKILL_EVAL_CASES: usize = 200;

const REMOTE_REF_CODE: &str = "skill.eval.remote_ref_denied";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillEvalError {
    pub code: &'static str,
    pub message: String,
}

impl SkillEvalError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: sanitize_failure_reason(&message.into()),
        }
    }
}

impl fmt::Display for SkillEvalError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl Error for SkillEvalError {}

#[derive(Debug, Clone, PartialEq)]
pub struct SkillEvalOutput {
    pub output: Option<Value>,
    pub latency_ms: u64,
    pub total_tokens: u64,
}

pub struct SkillEvalContext {
    pub descriptor: SkillPackageDescriptor,
    pub input_schema_source: Option<String>,
    pub output_schema_source: Option<String>,
    estimated_tokens: u32,
    budget_posture: SkillAuthoringBudgetPosture,
    cases: Vec<SkillEvalCaseInput>,
    input_validator: Option<Validator>,
    output_validator: Option<Validator>,
}

impl SkillEvalContext {
    pub fn cases(&self) -> &[SkillEvalCaseInput] {
        &self.cases
    }

    pub fn skill_body(&self) -> String {
        self.descriptor
            .context_blocks
            .iter()
            .map(|block| block.content.as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    pub fn evaluate_contract(&self) -> Vec<SkillEvalCaseResult> {
        self.cases
            .iter()
            .map(|case| self.evaluate_contract_case(case))
            .collect()
    }

    pub fn evaluate_predictions(
        &self,
        predictions: &BTreeMap<String, SkillEvalOutput>,
    ) -> Result<Vec<SkillEvalCaseResult>, SkillEvalError> {
        let known: BTreeSet<&str> = self.cases.iter().map(|case| case.name.as_str()).collect();
        if let Some(unknown) = predictions
            .keys()
            .find(|name| !known.contains(name.as_str()))
        {
            return Err(SkillEvalError::new(
                "skill.eval.invalid_predictions",
                format!("prediction references unknown case: {unknown}"),
            ));
        }
        Ok(self
            .cases
            .iter()
            .map(|case| match predictions.get(&case.name) {
                Some(output) => self.evaluate_case_output(
                    SkillEvalMode::Predictions,
                    case,
                    output.output.as_ref(),
                    output.latency_ms,
                    output.total_tokens,
                ),
                None => {
                    let input_failures = self.validate_input(&case.input);
                    let input_schema_valid = input_failures.is_empty();
                    let mut failure_reasons = input_failures;
                    failure_reasons.push("prediction missing for case".to_owned());
                    let assertions_required = effective_assertions(case, SkillEvalMode::Predictions);
                    SkillEvalCaseResult {
                        name: sanitize_failure_reason(&case.name),
                        passed: false,
                        input_schema_valid,
                        output_schema_valid: false,
                        assertions_passed: 0,
                        assertions_failed: assertions_required.len() as u32,
                        failure_reasons,
                        latency_ms: 0,
                        total_tokens: 0,
                    }
                }
            })
            .collect())
    }

    pub fn evaluate_contract_case(&self, case: &SkillEvalCaseInput) -> SkillEvalCaseResult {
        let mut failure_reasons = Vec::new();
        let input_failures = self.validate_input(&case.input);
        let input_schema_valid = input_failures.is_empty();
        failure_reasons.extend(input_failures);
        let (output_schema_valid, output_failures) = match (&case.output, &self.output_validator) {
            (Some(output), Some(validator)) => {
                let failures = collect_schema_failures(validator, output, "output");
                (failures.is_empty(), failures)
            }
            _ => (true, Vec::new()),
        };
        failure_reasons.extend(output_failures);
        let outcome = match &case.output {
            Some(output) => evaluate_case_assertions(output, &case.assertions),
            None if case.assertions.is_empty() => Default::default(),
            None => evaluate_case_assertions(&Value::Null, &case.assertions),
        };
        failure_reasons.extend(outcome.failure_reasons);
        let passed = input_schema_valid && output_schema_valid && outcome.assertions_failed == 0;
        SkillEvalCaseResult {
            name: sanitize_failure_reason(&case.name),
            passed,
            input_schema_valid,
            output_schema_valid,
            assertions_passed: outcome.assertions_passed,
            assertions_failed: outcome.assertions_failed,
            failure_reasons,
            latency_ms: 0,
            total_tokens: 0,
        }
    }

    pub fn evaluate_case_output(
        &self,
        mode: SkillEvalMode,
        case: &SkillEvalCaseInput,
        output: Option<&Value>,
        latency_ms: u64,
        total_tokens: u64,
    ) -> SkillEvalCaseResult {
        let mut failure_reasons = Vec::new();
        let input_failures = self.validate_input(&case.input);
        let input_schema_valid = input_failures.is_empty();
        failure_reasons.extend(input_failures);
        let Some(output) = output else {
            return SkillEvalCaseResult {
                name: sanitize_failure_reason(&case.name),
                passed: false,
                input_schema_valid,
                output_schema_valid: false,
                assertions_passed: 0,
                assertions_failed: 0,
                failure_reasons: if failure_reasons.is_empty() {
                    vec!["model output missing".to_owned()]
                } else {
                    failure_reasons
                },
                latency_ms,
                total_tokens,
            };
        };
        let (output_schema_valid, output_failures) = match &self.output_validator {
            Some(validator) => {
                let failures = collect_schema_failures(validator, output, "output");
                (failures.is_empty(), failures)
            }
            None => (true, Vec::new()),
        };
        failure_reasons.extend(output_failures);
        let assertions = effective_assertions(case, mode);
        let outcome = evaluate_case_assertions(output, &assertions);
        failure_reasons.extend(outcome.failure_reasons);
        let passed = input_schema_valid && output_schema_valid && outcome.assertions_failed == 0;
        SkillEvalCaseResult {
            name: sanitize_failure_reason(&case.name),
            passed,
            input_schema_valid,
            output_schema_valid,
            assertions_passed: outcome.assertions_passed,
            assertions_failed: outcome.assertions_failed,
            failure_reasons,
            latency_ms,
            total_tokens,
        }
    }

    pub fn skill_summary(&self) -> SkillEvalSkillSummary {
        SkillEvalSkillSummary {
            name: self.descriptor.metadata.name.clone(),
            version: self.descriptor.metadata.version.clone(),
            manifest_sha256: self.descriptor.source.manifest_sha256.clone(),
            scan_verdict: scan_verdict_label(&self.descriptor.scan.verdict).to_owned(),
            budget_posture: format!("{:?}", self.budget_posture),
            estimated_tokens: u64::from(self.estimated_tokens),
        }
    }

    // Live evaluation only includes the prefix selected by --max-cases.
    pub fn case_digests(&self, limit: usize) -> BTreeMap<String, String> {
        self.cases
            .iter()
            .take(limit)
            .map(|case| {
                let mut value = serde_json::to_value(case).expect("serializable eval case");
                value.sort_all_objects();
                let digest = Sha256::digest(value.to_string().as_bytes());
                (
                    sanitize_failure_reason(&case.name),
                    format!("sha256:{digest:x}"),
                )
            })
            .collect()
    }

    pub fn build_report(
        &self,
        mode: SkillEvalMode,
        model: Option<SkillEvalModelIdentity>,
        cases: Vec<SkillEvalCaseResult>,
    ) -> SkillEvalReport {
        let summary = SkillEvalReport::summarize_cases(&cases);
        let case_sha256 = self.case_digests(cases.len());
        SkillEvalReport {
            schema_version: SKILL_EVAL_SCHEMA_VERSION.to_owned(),
            generated_at: now_rfc3339(),
            dataset_sha256: dataset_digest(&case_sha256),
            case_sha256,
            mode,
            skill: self.skill_summary(),
            model,
            summary,
            cases,
            baseline_diff: None,
        }
    }

    fn validate_input(&self, input: &Value) -> Vec<String> {
        match &self.input_validator {
            Some(validator) => collect_schema_failures(validator, input, "input"),
            None => Vec::new(),
        }
    }
}

fn scan_verdict_label(verdict: &SkillPackageScanVerdict) -> &'static str {
    match verdict {
        SkillPackageScanVerdict::Allow => "Allow",
        SkillPackageScanVerdict::Warn => "Warn",
        SkillPackageScanVerdict::Block => "Block",
    }
}

fn effective_assertions(case: &SkillEvalCaseInput, mode: SkillEvalMode) -> Vec<SkillEvalAssertion> {
    if !case.assertions.is_empty() || mode == SkillEvalMode::ContractOnly {
        return case.assertions.clone();
    }
    let Some(golden) = case.output.as_ref().and_then(Value::as_object) else {
        return Vec::new();
    };
    golden
        .iter()
        .filter(|(_, value)| value.is_string() || value.is_boolean() || value.is_number())
        .map(|(key, value)| SkillEvalAssertion::Equals {
            pointer: format!("/{}", key.replace('~', "~0").replace('/', "~1")),
            expected: value.clone(),
        })
        .collect()
}

fn collect_schema_failures(validator: &Validator, instance: &Value, label: &str) -> Vec<String> {
    validator
        .iter_errors(instance)
        .take(3)
        .map(|error| {
            sanitize_failure_reason(&format!(
                "{label} schema violation: {}",
                error.masked_with("[REDACTED]")
            ))
        })
        .collect()
}

struct OfflineSchemaRetriever;

impl Retrieve for OfflineSchemaRetriever {
    fn retrieve(
        &self,
        _uri: &Uri<String>,
    ) -> Result<Value, Box<dyn Error + Send + Sync>> {
        Err(REMOTE_REF_CODE.into())
    }
}

fn reject_external_refs(document: &Value) -> Result<(), SkillEvalError> {
    match document {
        Value::Object(map) => {
            for key in ["$ref", "$dynamicRef", "$recursiveRef"] {
                if let Some(Value::String(reference)) = map.get(key) {
                    if !reference.starts_with('#') {
                        return Err(SkillEvalError::new(
                            REMOTE_REF_CODE,
                            format!("external schema reference denied: {key}"),
                        ));
                    }
                }
            }
            for value in map.values() {
                reject_external_refs(value)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                reject_external_refs(item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn compile_schema(document: &Value, label: &str) -> Result<Validator, SkillEvalError> {
    reject_external_refs(document)?;
    jsonschema::options()
        .should_validate_formats(false)
        .with_retriever(OfflineSchemaRetriever)
        .build(document)
        .map_err(|error| {
            if error.to_string().contains(REMOTE_REF_CODE) {
                SkillEvalError::new(
                    REMOTE_REF_CODE,
                    "external schema reference denied during compilation",
                )
            } else {
                SkillEvalError::new(
                    "skill.eval.invalid_schema",
                    format!("{label} is not a valid JSON schema"),
                )
            }
        })
}

fn read_bounded_regular_file(
    path: &Path,
    limit: u64,
    error_code: &'static str,
) -> Result<Vec<u8>, SkillEvalError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            SkillEvalError::new(error_code, "file not found")
        } else {
            SkillEvalError::new(error_code, "file is unavailable")
        }
    })?;
    if is_symlink_or_reparse_point(&metadata) {
        return Err(SkillEvalError::new(
            error_code,
            "symlink or reparse point is not allowed",
        ));
    }
    if !metadata.is_file() {
        return Err(SkillEvalError::new(
            error_code,
            "path is not a regular file",
        ));
    }
    if metadata.len() > limit {
        return Err(SkillEvalError::new(error_code, "file exceeds the size limit"));
    }
    read_verified_skill_file(path, limit).map_err(|error| match error {
        SkillIoError::Io(io_error) if io_error.kind() == std::io::ErrorKind::NotFound => {
            SkillEvalError::new(error_code, "file not found")
        }
        SkillIoError::TooLarge => SkillEvalError::new(error_code, "file exceeds the size limit"),
        SkillIoError::NonRegular => {
            SkillEvalError::new(error_code, "symlink or reparse point is not allowed")
        }
        SkillIoError::Changed => SkillEvalError::new(error_code, "file changed while reading"),
        _ => SkillEvalError::new(error_code, "file cannot be safely read"),
    })
}

fn read_optional_package_file(
    path: &Path,
    limit: u64,
    error_code: &'static str,
) -> Result<Option<Vec<u8>>, SkillEvalError> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(SkillEvalError::new(error_code, "file is unavailable")),
        Ok(_) => read_bounded_regular_file(path, limit, error_code).map(Some),
    }
}

async fn scan_package(
    package_dir: &Path,
) -> Result<(SkillPackageDescriptor, PathBuf), SkillEvalError> {
    let metadata = std::fs::symlink_metadata(package_dir).map_err(|_| {
        SkillEvalError::new(
            "skill.eval.package_not_found",
            "skill package directory is unavailable",
        )
    })?;
    if is_symlink_or_reparse_point(&metadata) || !metadata.is_dir() {
        return Err(SkillEvalError::new(
            "skill.eval.package_blocked",
            "skill package directory is unsafe or not a directory",
        ));
    }
    let canonical_dir = package_dir.canonicalize().map_err(|_| {
        SkillEvalError::new(
            "skill.eval.package_not_found",
            "skill package directory cannot be resolved",
        )
    })?;
    let descriptor = FilesystemSkillCatalog::scan_directory_package_at(&canonical_dir).map_err(
        |error| {
            SkillEvalError::new(
                "skill.eval.scan_failed",
                format!("skill package scan failed: {error}"),
            )
        },
    )?;
    if descriptor.format != SkillPackageFormat::DirectorySkillPackage {
        return Err(SkillEvalError::new(
            "skill.eval.package_blocked",
            "skill package is not a directory skill package",
        ));
    }
    if descriptor.scan.verdict == SkillPackageScanVerdict::Block || !descriptor.is_attachable {
        let detail = descriptor.scan.reasons.join("; ");
        return Err(SkillEvalError::new(
            "skill.eval.package_blocked",
            if detail.is_empty() {
                "skill package scan verdict is Block".to_owned()
            } else {
                format!("skill package scan verdict is Block: {detail}")
            },
        ));
    }
    Ok((descriptor, canonical_dir))
}

fn parse_dataset(bytes: &[u8]) -> Result<Vec<SkillEvalCaseInput>, SkillEvalError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| {
        SkillEvalError::new("skill.eval.invalid_dataset", "dataset is not valid JSON")
    })?;
    let items = match value {
        Value::Array(items) => items,
        Value::Object(mut map) => match map.remove("cases") {
            Some(Value::Array(items)) => items,
            _ => {
                return Err(SkillEvalError::new(
                    "skill.eval.invalid_dataset",
                    "dataset object must contain a cases array",
                ))
            }
        },
        _ => {
            return Err(SkillEvalError::new(
                "skill.eval.invalid_dataset",
                "dataset must be an array or an object with cases",
            ))
        }
    };
    if items.len() > MAX_SKILL_EVAL_CASES {
        return Err(SkillEvalError::new(
            "skill.eval.invalid_dataset",
            format!("dataset exceeds {MAX_SKILL_EVAL_CASES} cases"),
        ));
    }
    let mut seen = BTreeSet::new();
    let mut cases = Vec::with_capacity(items.len());
    for item in items {
        let case: SkillEvalCaseInput = serde_json::from_value(item).map_err(|_| {
            SkillEvalError::new("skill.eval.invalid_dataset", "dataset case is invalid")
        })?;
        if case.name.trim().is_empty()
            || case.name.len() > 256
            || case.name.chars().any(char::is_control)
        {
            return Err(SkillEvalError::new(
                "skill.eval.invalid_dataset",
                "dataset case name is invalid",
            ));
        }
        if !seen.insert(sanitize_failure_reason(&case.name)) {
            return Err(SkillEvalError::new(
                "skill.eval.invalid_dataset",
                "dataset contains duplicate case names",
            ));
        }
        cases.push(case);
    }
    Ok(cases)
}

fn parse_predictions(
    bytes: &[u8],
) -> Result<BTreeMap<String, SkillEvalOutput>, SkillEvalError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| {
        SkillEvalError::new("skill.eval.invalid_predictions", "predictions file is not valid JSON")
    })?;
    let mut predictions = BTreeMap::new();
    match value {
        Value::Array(items) => {
            if items.len() > MAX_SKILL_EVAL_CASES * 4 {
                return Err(SkillEvalError::new(
                    "skill.eval.invalid_predictions",
                    "predictions file has too many entries",
                ));
            }
            for item in items {
                let Value::Object(map) = item else {
                    return Err(SkillEvalError::new(
                        "skill.eval.invalid_predictions",
                        "prediction entry must be an object",
                    ));
                };
                let name = map
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.trim().is_empty())
                    .ok_or_else(|| {
                        SkillEvalError::new(
                            "skill.eval.invalid_predictions",
                            "prediction entry requires a name",
                        )
                    })?
                    .to_owned();
                let latency_ms = map
                    .get("latency_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let total_tokens = map
                    .get("total_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let output = map.get("output").cloned();
                if predictions
                    .insert(
                        name,
                        SkillEvalOutput {
                            output,
                            latency_ms,
                            total_tokens,
                        },
                    )
                    .is_some()
                {
                    return Err(SkillEvalError::new(
                        "skill.eval.invalid_predictions",
                        "predictions contain duplicate names",
                    ));
                }
            }
        }
        Value::Object(map) => {
            for (name, output) in map {
                predictions.insert(
                    name,
                    SkillEvalOutput {
                        output: Some(output),
                        latency_ms: 0,
                        total_tokens: 0,
                    },
                );
            }
        }
        _ => {
            return Err(SkillEvalError::new(
                "skill.eval.invalid_predictions",
                "predictions must be an array or an object",
            ))
        }
    }
    Ok(predictions)
}

fn now_rfc3339() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned())
}

pub async fn load_skill_eval_context(
    package_dir: &Path,
    dataset_path: Option<&Path>,
) -> Result<SkillEvalContext, SkillEvalError> {
    let (descriptor, canonical_dir) = scan_package(package_dir).await?;
    // Evaluate the fully attached package, including its reference and catalog indexes.
    let projection = project_skill_authoring_render(
        &skill_context_blocks_with_references(&descriptor),
        &[SkillIndexEntry::from(&descriptor)],
    );
    if projection.budget_posture != SkillAuthoringBudgetPosture::WithinLimit {
        return Err(SkillEvalError::new(
            "skill.eval.budget_exceeded",
            format!(
                "rendered skill exceeds budget: {} bytes (limit {})",
                projection.estimated_bytes, projection.limit_bytes
            ),
        ));
    }

    let input_schema_source = read_optional_package_file(
        &canonical_dir.join("input.schema.json"),
        MAX_SKILL_EVAL_SCHEMA_BYTES,
        "skill.eval.invalid_schema",
    )?
    .map(String::from_utf8)
    .transpose()
    .map_err(|_| {
        SkillEvalError::new("skill.eval.invalid_schema", "input schema is not valid UTF-8")
    })?;
    let output_schema_source = read_optional_package_file(
        &canonical_dir.join("output.schema.json"),
        MAX_SKILL_EVAL_SCHEMA_BYTES,
        "skill.eval.invalid_schema",
    )?
    .map(String::from_utf8)
    .transpose()
    .map_err(|_| {
        SkillEvalError::new("skill.eval.invalid_schema", "output schema is not valid UTF-8")
    })?;

    let input_validator = input_schema_source
        .as_deref()
        .map(|source| -> Result<Validator, SkillEvalError> {
            let document: Value = serde_json::from_str(source).map_err(|_| {
                SkillEvalError::new("skill.eval.invalid_schema", "input schema is not valid JSON")
            })?;
            compile_schema(&document, "input.schema.json")
        })
        .transpose()?;
    let output_validator = output_schema_source
        .as_deref()
        .map(|source| -> Result<Validator, SkillEvalError> {
            let document: Value = serde_json::from_str(source).map_err(|_| {
                SkillEvalError::new("skill.eval.invalid_schema", "output schema is not valid JSON")
            })?;
            compile_schema(&document, "output.schema.json")
        })
        .transpose()?;

    let dataset_bytes = match dataset_path {
        Some(path) => read_bounded_regular_file(
            path,
            MAX_SKILL_EVAL_DATASET_BYTES,
            "skill.eval.invalid_dataset",
        )
        .map_err(|error| {
            SkillEvalError::new("skill.eval.invalid_dataset", error.message)
        })?,
        None => match read_optional_package_file(
            &canonical_dir.join("examples.json"),
            MAX_SKILL_EVAL_DATASET_BYTES,
            "skill.eval.invalid_dataset",
        )? {
            Some(bytes) => bytes,
            None => {
                return Err(SkillEvalError::new(
                    "skill.eval.dataset_missing",
                    "no --dataset was provided and examples.json is missing",
                ))
            }
        },
    };
    let cases = parse_dataset(&dataset_bytes)?;

    Ok(SkillEvalContext {
        estimated_tokens: projection.estimated_tokens,
        budget_posture: projection.budget_posture,
        descriptor,
        input_schema_source,
        output_schema_source,
        cases,
        input_validator,
        output_validator,
    })
}

fn dataset_digest(cases: &BTreeMap<String, String>) -> String {
    let bytes = serde_json::to_vec(cases).expect("serializable case hashes");
    format!("sha256:{:x}", Sha256::digest(bytes))
}

pub fn validate_eval_baseline(
    baseline: &SkillEvalReport,
    skill_name: &str,
    mode: SkillEvalMode,
    current: &BTreeMap<String, String>,
) -> Result<(), SkillEvalError> {
    let invalid = |reason| SkillEvalError::new("skill.eval.invalid_baseline", reason);
    if baseline.skill.name != skill_name || baseline.mode != mode {
        return Err(invalid("baseline skill name or evaluation mode differs"));
    }
    let names: BTreeSet<_> = baseline.cases.iter().map(|case| &case.name).collect();
    if baseline.dataset_sha256 != dataset_digest(&baseline.case_sha256)
        || names.len() != baseline.cases.len()
        || !names.iter().copied().eq(baseline.case_sha256.keys())
        || baseline.summary != SkillEvalReport::summarize_cases(&baseline.cases)
    {
        return Err(invalid(
            "baseline metadata missing or inconsistent. Regenerate the report.",
        ));
    }
    if current.iter().any(|(name, hash)| {
        baseline
            .case_sha256
            .get(name)
            .is_some_and(|old| old != hash)
    }) {
        return Err(invalid(
            "baseline case input, golden output or assertions changed",
        ));
    }
    Ok(())
}

pub fn load_eval_baseline(path: &Path) -> Result<SkillEvalReport, SkillEvalError> {
    let bytes = read_bounded_regular_file(
        path,
        MAX_SKILL_EVAL_BASELINE_BYTES,
        "skill.eval.invalid_baseline",
    )?;
    let report: SkillEvalReport = serde_json::from_slice(&bytes).map_err(|_| {
        SkillEvalError::new(
            "skill.eval.invalid_baseline",
            "baseline report is not valid JSON",
        )
    })?;
    if report.schema_version != SKILL_EVAL_SCHEMA_VERSION {
        return Err(SkillEvalError::new(
            "skill.eval.invalid_baseline",
            "baseline report schema_version is unsupported",
        ));
    }
    Ok(report)
}

pub fn apply_eval_baseline(
    report: &mut SkillEvalReport,
    baseline_path: &Path,
) -> Result<(), SkillEvalError> {
    let baseline = load_eval_baseline(baseline_path)?;
    validate_eval_baseline(&baseline, &report.skill.name, report.mode, &report.case_sha256)?;
    report.baseline_diff = Some(compare_eval_baseline(&baseline, report));
    Ok(())
}

pub async fn evaluate_skill_package_offline(
    package_dir: &Path,
    dataset_path: Option<&Path>,
    predictions_path: Option<&Path>,
    baseline_path: Option<&Path>,
) -> Result<SkillEvalReport, SkillEvalError> {
    let context = load_skill_eval_context(package_dir, dataset_path).await?;
    let (mode, cases) = match predictions_path {
        Some(path) => {
            let bytes = read_bounded_regular_file(
                path,
                MAX_SKILL_EVAL_PREDICTIONS_BYTES,
                "skill.eval.invalid_predictions",
            )?;
            let predictions = parse_predictions(&bytes)?;
            (SkillEvalMode::Predictions, context.evaluate_predictions(&predictions)?)
        }
        None => (SkillEvalMode::ContractOnly, context.evaluate_contract()),
    };
    let mut report = context.build_report(mode, None, cases);
    if let Some(path) = baseline_path {
        apply_eval_baseline(&mut report, path)?;
    }
    Ok(report)
}
