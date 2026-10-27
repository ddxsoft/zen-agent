//! Generic durable output facts. Client DTOs cannot grant validation or ready state.
use super::*;
use serde_json::json;
use sha2::{Digest, Sha256};

fn hash(raw: &str) -> String {
    format!("{:x}", Sha256::digest(raw.as_bytes()))
}
fn encoded_bytes(raw: &str) -> AccessResult<usize> {
    Ok(serde_json::to_vec(raw)
        .map_err(|_| AccessError::invalid_input())?
        .len())
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputCommand {
    pub client_output_id: String,
    pub preset_id: String,
    pub preset_revision: String,
    pub artifact_refs: Vec<ArtifactRef>,
    pub question: String,
}
impl OutputCommand {
    pub fn validate(&self) -> AccessResult<()> {
        let mut ids = std::collections::HashSet::new();
        if Uuid::parse_str(&self.client_output_id).is_err()
            || self.client_output_id.len() != 36
            || !(2..=4).contains(&self.artifact_refs.len())
            || self.question.trim().is_empty()
            || self.question.len() > 4096
            || self.preset_id.is_empty()
            || self.preset_id.len() > 128
            || self.preset_revision.is_empty()
            || self.preset_revision.len() > 128
        {
            return Err(AccessError::invalid_input());
        }
        for r in &self.artifact_refs {
            if Uuid::parse_str(&r.artifact_id).is_err() || !ids.insert(&r.artifact_id) {
                return Err(AccessError::invalid_input());
            }
        }
        Ok(())
    }
    pub fn intent_digest(&self) -> AccessResult<String> {
        self.validate()?;
        Ok(hash(
            &serde_json::to_string(self).map_err(|_| AccessError::invalid_input())?,
        ))
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct FrozenOutputContext {
    json: String,
    sha256: String,
}
impl FrozenOutputContext {
    pub fn from_value(value: Value) -> AccessResult<Self> {
        Self::from_json(serde_json::to_string(&value).map_err(|_| AccessError::invalid_input())?)
    }
    pub fn from_json(json: String) -> AccessResult<Self> {
        parse_json_strict(&json)?;
        if encoded_bytes(&json)? > 24576 {
            return Err(AccessError::new("context_too_large", 413, false));
        }
        Ok(Self {
            sha256: hash(&json),
            json,
        })
    }
    pub fn json(&self) -> &str {
        &self.json
    }
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputPhase {
    Queued,
    Generating,
    Validating,
    Ready,
    Failed,
    Cancelled,
    Interrupted,
}
impl OutputPhase {
    pub fn terminal(self) -> bool {
        matches!(
            self,
            Self::Ready | Self::Failed | Self::Cancelled | Self::Interrupted
        )
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputStage {
    Generation,
    Validation,
    Storage,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputStageStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Interrupted,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationResult {
    pub draft_json: String,
    pub model: Option<Value>,
    pub prompt_sha256: String,
    pub usage: Option<Value>,
}
impl GenerationResult {
    pub fn new(
        raw: String,
        model: Option<Value>,
        prompt_sha256: String,
        usage: Option<Value>,
    ) -> AccessResult<Self> {
        let value = parse_json_strict(&raw)?;
        let draft_json = serde_json::to_string(&value).map_err(|_| AccessError::invalid_input())?;
        if encoded_bytes(&draft_json)? > 16384 {
            return Err(AccessError::new("draft_too_large", 413, false));
        }
        Ok(Self {
            draft_json,
            model,
            prompt_sha256,
            usage,
        })
    }
    pub fn sha256(&self) -> String {
        hash(&self.draft_json)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationResult {
    pub valid: bool,
    pub context_sha256: String,
    pub document_sha256: String,
    pub validator_binding: String,
    pub validator_revision: String,
    pub payload: Value,
}
#[derive(Debug, Clone, Serialize)]
pub struct OutputRecord {
    pub output_id: String,
    pub owner: OwnerKey,
    pub session_id: String,
    pub turn_id: String,
    pub client_output_id: String,
    pub preset_id: String,
    pub preset_revision: String,
    pub preset_digest: String,
    pub command: OutputCommand,
    pub record_revision: u64,
    pub phase: OutputPhase,
    pub failure_stage: Option<OutputStage>,
    pub error_code: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub intent_digest: String,
    pub execution_input_digest: String,
    pub frozen: FrozenOutputContext,
    pub generation_result: Option<GenerationResult>,
    pub validation_result: Option<ValidationResult>,
    pub document: Option<Value>,
    pub failure_draft: Option<String>,
}
impl OutputRecord {
    pub fn queued(
        owner: OwnerKey,
        session_id: String,
        turn_id: String,
        command: OutputCommand,
        frozen: FrozenOutputContext,
        preset_digest: String,
    ) -> AccessResult<Self> {
        let intent_digest = command.intent_digest()?;
        let execution_input_digest=hash(&json!({"intent_digest":intent_digest,"preset_digest":preset_digest,"context_sha256":frozen.sha256()}).to_string());
        let now = OffsetDateTime::now_utc();
        Ok(Self {
            output_id: Uuid::new_v4().to_string(),
            owner,
            session_id,
            turn_id,
            client_output_id: command.client_output_id.clone(),
            preset_id: command.preset_id.clone(),
            preset_revision: command.preset_revision.clone(),
            preset_digest,
            command,
            record_revision: 0,
            phase: OutputPhase::Queued,
            failure_stage: None,
            error_code: None,
            created_at: now,
            updated_at: now,
            intent_digest,
            execution_input_digest,
            frozen,
            generation_result: None,
            validation_result: None,
            document: None,
            failure_draft: None,
        })
    }
    /// Storage is a trusted boundary; frozen context still cannot be HTTP-deserialized.
    pub fn from_storage(mut value: Value) -> AccessResult<Self> {
        let frozen_value = value
            .as_object_mut()
            .and_then(|v| v.remove("frozen"))
            .ok_or_else(AccessError::invalid_result)?;
        let frozen = FrozenOutputContext::from_json(
            frozen_value["json"]
                .as_str()
                .ok_or_else(AccessError::invalid_result)?
                .into(),
        )?;
        if frozen_value["sha256"].as_str() != Some(frozen.sha256()) {
            return Err(AccessError::invalid_result());
        }
        #[derive(Deserialize)]
        struct Stored {
            output_id: String,
            owner: OwnerKey,
            session_id: String,
            turn_id: String,
            client_output_id: String,
            preset_id: String,
            preset_revision: String,
            preset_digest: String,
            command: OutputCommand,
            record_revision: u64,
            phase: OutputPhase,
            failure_stage: Option<OutputStage>,
            error_code: Option<String>,
            #[serde(with = "time::serde::rfc3339")]
            created_at: OffsetDateTime,
            #[serde(with = "time::serde::rfc3339")]
            updated_at: OffsetDateTime,
            intent_digest: String,
            execution_input_digest: String,
            generation_result: Option<GenerationResult>,
            validation_result: Option<ValidationResult>,
            document: Option<Value>,
            failure_draft: Option<String>,
        }
        let r: Stored = serde_json::from_value(value).map_err(|_| AccessError::invalid_result())?;
        if r.command.intent_digest()? != r.intent_digest {
            return Err(AccessError::invalid_result());
        }
        Ok(Self {
            output_id: r.output_id,
            owner: r.owner,
            session_id: r.session_id,
            turn_id: r.turn_id,
            client_output_id: r.client_output_id,
            preset_id: r.preset_id,
            preset_revision: r.preset_revision,
            preset_digest: r.preset_digest,
            command: r.command,
            record_revision: r.record_revision,
            phase: r.phase,
            failure_stage: r.failure_stage,
            error_code: r.error_code,
            created_at: r.created_at,
            updated_at: r.updated_at,
            intent_digest: r.intent_digest,
            execution_input_digest: r.execution_input_digest,
            frozen,
            generation_result: r.generation_result,
            validation_result: r.validation_result,
            document: r.document,
            failure_draft: r.failure_draft,
        })
    }
}
#[derive(Debug, Clone)]
pub enum OutputClaim {
    Created(OutputRecord),
    Replay(OutputRecord),
}
#[derive(Debug, Clone)]
pub struct OutputUpdate {
    pub phase: OutputPhase,
    pub failure_stage: Option<OutputStage>,
    pub error_code: Option<String>,
    pub generation_result: Option<GenerationResult>,
    pub validation_result: Option<ValidationResult>,
    pub failure_draft: Option<String>,
}
impl OutputUpdate {
    pub fn phase(phase: OutputPhase) -> Self {
        Self {
            phase,
            failure_stage: None,
            error_code: None,
            generation_result: None,
            validation_result: None,
            failure_draft: None,
        }
    }
}
/// Only the trusted application hook accepts an admitted validator result and calls this.
#[derive(Debug, Clone)]
pub struct ValidatedOutput {
    generation: GenerationResult,
    validation: ValidationResult,
    document: Value,
}
impl ValidatedOutput {
    pub fn new(
        frozen: &FrozenOutputContext,
        generation: GenerationResult,
        validation: ValidationResult,
        document: Value,
    ) -> AccessResult<Self> {
        if !validation.valid
            || validation.context_sha256 != frozen.sha256()
            || validation.document_sha256 != generation.sha256()
            || document.get("draft") != Some(&parse_json_strict(&generation.draft_json)?)
            || document.get("context") != Some(&parse_json_strict(frozen.json())?)
            || !document.get("provenance").is_some_and(Value::is_object)
        {
            return Err(AccessError::invalid_result());
        }
        Ok(Self {
            generation,
            validation,
            document,
        })
    }
    pub fn generation(&self) -> &GenerationResult {
        &self.generation
    }
    pub fn validation(&self) -> &ValidationResult {
        &self.validation
    }
    pub fn document(&self) -> &Value {
        &self.document
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct OutputView {
    pub schema_version: &'static str,
    pub output_id: String,
    pub session_id: String,
    pub turn_id: String,
    pub client_output_id: String,
    pub preset_id: String,
    pub preset_revision: String,
    pub record_revision: u64,
    pub phase: OutputPhase,
    pub failure_stage: Option<OutputStage>,
    pub error_code: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub intent_digest: String,
    pub execution_input_digest: String,
    pub generation_status: OutputStageStatus,
    pub validation_status: OutputStageStatus,
    pub storage_status: OutputStageStatus,
    pub execution_blocked: bool,
    pub generation_result: Option<GenerationResult>,
    pub validation_result: Option<ValidationResult>,
    pub document: Option<Value>,
    pub failure_draft: Option<String>,
}
impl OutputView {
    pub fn summary(mut self) -> Self {
        self.generation_result = None;
        self.validation_result = None;
        self.document = None;
        self.failure_draft = None;
        self
    }
}
fn unfinished(r: &OutputRecord, stage: OutputStage) -> OutputStageStatus {
    if r.failure_stage == Some(stage) {
        return match r.phase {
            OutputPhase::Failed => OutputStageStatus::Failed,
            OutputPhase::Cancelled => OutputStageStatus::Cancelled,
            OutputPhase::Interrupted => OutputStageStatus::Interrupted,
            _ => OutputStageStatus::Pending,
        };
    }
    if matches!(
        (r.phase, stage),
        (OutputPhase::Generating, OutputStage::Generation)
            | (OutputPhase::Validating, OutputStage::Validation)
    ) {
        OutputStageStatus::Running
    } else {
        OutputStageStatus::Pending
    }
}
pub fn project_output(r: &OutputRecord, a: &MessageAdmission) -> AccessResult<OutputView> {
    if r.owner != a.owner
        || r.turn_id != a.turn_id
        || r.session_id != a.session_id
        || (r.phase == OutputPhase::Validating && r.generation_result.is_none())
    {
        return Err(AccessError::invalid_result());
    }
    if r.phase == OutputPhase::Ready {
        ValidatedOutput::new(
            &r.frozen,
            r.generation_result
                .clone()
                .ok_or_else(AccessError::invalid_result)?,
            r.validation_result
                .clone()
                .ok_or_else(AccessError::invalid_result)?,
            r.document.clone().ok_or_else(AccessError::invalid_result)?,
        )?;
    } else if r.document.is_some() {
        return Err(AccessError::invalid_result());
    }
    let generation_status = if r.generation_result.is_some() {
        OutputStageStatus::Succeeded
    } else {
        unfinished(r, OutputStage::Generation)
    };
    let validation_status = match &r.validation_result {
        Some(v)
            if v.valid
                && v.context_sha256 == r.frozen.sha256()
                && r.generation_result
                    .as_ref()
                    .is_some_and(|g| v.document_sha256 == g.sha256()) =>
        {
            OutputStageStatus::Succeeded
        }
        Some(_) => OutputStageStatus::Failed,
        None => unfinished(r, OutputStage::Validation),
    };
    let storage_status = if r.phase == OutputPhase::Ready {
        OutputStageStatus::Succeeded
    } else {
        unfinished(r, OutputStage::Storage)
    };
    Ok(OutputView {
        schema_version: "mobile-api-v1",
        output_id: r.output_id.clone(),
        session_id: r.session_id.clone(),
        turn_id: r.turn_id.clone(),
        client_output_id: r.client_output_id.clone(),
        preset_id: r.preset_id.clone(),
        preset_revision: r.preset_revision.clone(),
        record_revision: r.record_revision,
        phase: r.phase,
        failure_stage: r.failure_stage,
        error_code: r.error_code.clone(),
        created_at: r.created_at,
        updated_at: r.updated_at,
        intent_digest: r.intent_digest.clone(),
        execution_input_digest: r.execution_input_digest.clone(),
        generation_status,
        validation_status,
        storage_status,
        execution_blocked: a.execution_blocked,
        generation_result: r.generation_result.clone(),
        validation_result: r.validation_result.clone(),
        document: r.document.clone(),
        failure_draft: r.failure_draft.clone(),
    })
}
