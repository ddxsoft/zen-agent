//! Backend-neutral sandbox runtime lifecycle and evidence contracts.

use std::collections::BTreeSet;
use std::fmt::{self, Write as _};
use std::marker::PhantomData;

use serde::de::{SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    canonical_bytes, domain_digest, BackendKind, CanonicalInteger, CanonicalJsonValue,
    CapabilitySet, ExecutionIdentity, ExecutionMode, ResourceBinding, SandboxExecutionPlan,
    SandboxRequestIdentity, SecurityDigest, BACKEND_ATTESTATION_DOMAIN_V1,
};

const MAX_SAFE_COUNTER: u64 = 9_007_199_254_740_991;
const MIB: usize = 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 16 * MIB;
const MAX_PERSISTED_JSON_BYTES: usize = 65_536;

struct BoundedVec<T, const N: usize>(Vec<T>);

impl<'de, T, const N: usize> Deserialize<'de> for BoundedVec<T, N>
where
    T: Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct BoundedVecVisitor<T, const N: usize>(PhantomData<T>);

        impl<'de, T, const N: usize> Visitor<'de> for BoundedVecVisitor<T, N>
        where
            T: Deserialize<'de>,
        {
            type Value = BoundedVec<T, N>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(formatter, "an array with at most {N} items")
            }

            fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                if sequence.size_hint().is_some_and(|size| size > N) {
                    return Err(serde::de::Error::custom("bounded array exceeds item limit"));
                }
                let mut values = Vec::with_capacity(sequence.size_hint().unwrap_or(0).min(N));
                while let Some(value) = sequence.next_element()? {
                    if values.len() == N {
                        return Err(serde::de::Error::custom("bounded array exceeds item limit"));
                    }
                    values.push(value);
                }
                Ok(BoundedVec(values))
            }
        }

        deserializer.deserialize_seq(BoundedVecVisitor(PhantomData))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SandboxErrorCode {
    ApprovalExpired,
    AuditUnavailable,
    BackendUnavailable,
    CapabilityMismatch,
    ExecutionPlanStale,
    FilesystemEscape,
    ImageStale,
    ImageUnavailable,
    LeaseStateInvalid,
    NetworkDenied,
    OutputApplyAmbiguous,
    OutputApplyConflict,
    OutputLimitExceeded,
    ReconcileFailed,
    ResourceIdentityChanged,
    SessionExpired,
    StartAmbiguous,
    TerminationFailed,
}

impl SandboxErrorCode {
    const ALL: [Self; 18] = [
        Self::ApprovalExpired,
        Self::AuditUnavailable,
        Self::BackendUnavailable,
        Self::CapabilityMismatch,
        Self::ExecutionPlanStale,
        Self::FilesystemEscape,
        Self::ImageStale,
        Self::ImageUnavailable,
        Self::LeaseStateInvalid,
        Self::NetworkDenied,
        Self::OutputApplyAmbiguous,
        Self::OutputApplyConflict,
        Self::OutputLimitExceeded,
        Self::ReconcileFailed,
        Self::ResourceIdentityChanged,
        Self::SessionExpired,
        Self::StartAmbiguous,
        Self::TerminationFailed,
    ];

    pub const fn all() -> &'static [Self] {
        &Self::ALL
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ApprovalExpired => "sandbox.approval_expired",
            Self::AuditUnavailable => "sandbox.audit_unavailable",
            Self::BackendUnavailable => "sandbox.backend_unavailable",
            Self::CapabilityMismatch => "sandbox.capability_mismatch",
            Self::ExecutionPlanStale => "sandbox.execution_plan_stale",
            Self::FilesystemEscape => "sandbox.filesystem_escape",
            Self::ImageStale => "sandbox.image_stale",
            Self::ImageUnavailable => "sandbox.image_unavailable",
            Self::LeaseStateInvalid => "sandbox.lease_state_invalid",
            Self::NetworkDenied => "sandbox.network_denied",
            Self::OutputApplyAmbiguous => "sandbox.output_apply_ambiguous",
            Self::OutputApplyConflict => "sandbox.output_apply_conflict",
            Self::OutputLimitExceeded => "sandbox.output_limit_exceeded",
            Self::ReconcileFailed => "sandbox.reconcile_failed",
            Self::ResourceIdentityChanged => "sandbox.resource_identity_changed",
            Self::SessionExpired => "sandbox.session_expired",
            Self::StartAmbiguous => "sandbox.start_ambiguous",
            Self::TerminationFailed => "sandbox.termination_failed",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == value)
    }
}

impl Serialize for SandboxErrorCode {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for SandboxErrorCode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).ok_or_else(|| serde::de::Error::custom("unknown sandbox error code"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SandboxRuntimeError {
    code: SandboxErrorCode,
    detail: String,
}

impl SandboxRuntimeError {
    pub fn new(code: SandboxErrorCode, detail: impl Into<String>) -> Result<Self, Self> {
        let detail = detail.into();
        if !valid_opaque(&detail, 256) {
            return Err(Self {
                code,
                detail: code.as_str().to_owned(),
            });
        }
        Ok(Self { code, detail })
    }

    pub fn from_code(code: SandboxErrorCode) -> Self {
        Self {
            code,
            detail: code.as_str().to_owned(),
        }
    }

    pub const fn code(&self) -> SandboxErrorCode {
        self.code
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }
}

impl std::fmt::Display for SandboxRuntimeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code.as_str(), self.detail)
    }
}

impl std::error::Error for SandboxRuntimeError {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SandboxRuntimeErrorWire {
    code: SandboxErrorCode,
    detail: String,
}

impl<'de> Deserialize<'de> for SandboxRuntimeError {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = SandboxRuntimeErrorWire::deserialize(deserializer)?;
        Self::new(wire.code, wire.detail).map_err(serde::de::Error::custom)
    }
}

macro_rules! uuid_identity {
    ($name:ident, $label:literal) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub struct $name(Uuid);

        impl $name {
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }

            pub fn parse(value: &str) -> Result<Self, SandboxRuntimeError> {
                let parsed = Uuid::parse_str(value).map_err(|_| {
                    SandboxRuntimeError::from_code(SandboxErrorCode::LeaseStateInvalid)
                })?;
                if parsed.hyphenated().to_string() != value {
                    return Err(SandboxRuntimeError::from_code(
                        SandboxErrorCode::LeaseStateInvalid,
                    ));
                }
                Ok(Self(parsed))
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(formatter, "{}", self.0.hyphenated())
            }
        }

        impl Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                serializer.serialize_str(&self.to_string())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                let value = String::deserialize(deserializer)?;
                Self::parse(&value).map_err(serde::de::Error::custom)
            }
        }
    };
}

uuid_identity!(SandboxLeaseId, "sandbox lease");
uuid_identity!(ProcessSessionId, "process session");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct BackendGeneration(u64);

impl BackendGeneration {
    pub fn new(value: u64) -> Result<Self, SandboxRuntimeError> {
        if !(1..=MAX_SAFE_COUNTER).contains(&value) {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        Ok(Self(value))
    }

    pub const fn value(self) -> u64 {
        self.0
    }
}

impl<'de> Deserialize<'de> for BackendGeneration {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = u64::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

macro_rules! validated_token {
    ($name:ident, $validator:expr, $code:expr) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn parse(value: impl Into<String>) -> Result<Self, SandboxRuntimeError> {
                let value = value.into();
                if !($validator)(&value) {
                    return Err(SandboxRuntimeError::from_code($code));
                }
                Ok(Self(value))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                let value = String::deserialize(deserializer)?;
                Self::parse(value).map_err(serde::de::Error::custom)
            }
        }
    };
}

fn valid_hex_token(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

validated_token!(
    LeaseNonce,
    valid_hex_token,
    SandboxErrorCode::LeaseStateInvalid
);

#[derive(Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct LeaseOwnerToken(String);

impl LeaseOwnerToken {
    pub fn parse(value: impl Into<String>) -> Result<Self, SandboxRuntimeError> {
        let value = value.into();
        if !valid_hex_token(&value) {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for LeaseOwnerToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("LeaseOwnerToken([REDACTED])")
    }
}

impl<'de> Deserialize<'de> for LeaseOwnerToken {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(value).map_err(serde::de::Error::custom)
    }
}

validated_token!(
    SandboxArtifactIdentity,
    |value: &str| valid_opaque(value, 256),
    SandboxErrorCode::LeaseStateInvalid
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackendFinding {
    code: String,
    value_digest: SecurityDigest,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BackendFindingWire {
    code: String,
    value_digest: SecurityDigest,
}

impl<'de> Deserialize<'de> for BackendFinding {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = BackendFindingWire::deserialize(deserializer)?;
        Self::new(wire.code, wire.value_digest).map_err(serde::de::Error::custom)
    }
}

impl BackendFinding {
    pub fn new(
        code: impl Into<String>,
        value_digest: SecurityDigest,
    ) -> Result<Self, SandboxRuntimeError> {
        let code = code.into();
        if !valid_opaque(&code, 128) {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        Ok(Self { code, value_digest })
    }

    pub fn code(&self) -> &str {
        &self.code
    }
    pub fn value_digest(&self) -> &SecurityDigest {
        &self.value_digest
    }

    fn validate(&self) -> Result<(), SandboxRuntimeError> {
        Self::new(self.code.clone(), self.value_digest.clone()).map(|_| ())
    }

    fn to_canonical_value(&self) -> CanonicalJsonValue {
        object(vec![
            ("code", string(&self.code)),
            ("value_digest", string(self.value_digest.as_str())),
        ])
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxProbeRequest {
    pub backend: BackendKind,
    pub required_controls: CapabilitySet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxPrepareRequest {
    lease_id: SandboxLeaseId,
    nonce: LeaseNonce,
    owner_token: LeaseOwnerToken,
}

impl SandboxPrepareRequest {
    pub fn new(lease_id: SandboxLeaseId, nonce: LeaseNonce, owner_token: LeaseOwnerToken) -> Self {
        Self {
            lease_id,
            nonce,
            owner_token,
        }
    }

    pub fn lease_id(&self) -> &SandboxLeaseId {
        &self.lease_id
    }
    pub fn nonce(&self) -> &LeaseNonce {
        &self.nonce
    }
    pub fn owner_token(&self) -> &LeaseOwnerToken {
        &self.owner_token
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SandboxAttestation {
    schema_revision: u16,
    backend: BackendKind,
    backend_version: String,
    supported_controls: CapabilitySet,
    image_digest: Option<SecurityDigest>,
    generation: BackendGeneration,
    findings: Vec<BackendFinding>,
    attestation_digest: SecurityDigest,
}

impl SandboxAttestation {
    pub fn new(
        backend: BackendKind,
        backend_version: String,
        supported_controls: CapabilitySet,
        image_digest: Option<SecurityDigest>,
        generation: BackendGeneration,
        mut findings: Vec<BackendFinding>,
    ) -> Result<Self, SandboxRuntimeError> {
        if !matches!(
            backend,
            BackendKind::Docker | BackendKind::WindowsNative | BackendKind::LinuxNative
        ) || !valid_opaque(&backend_version, 256)
            || findings.len() > 64
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        for finding in &findings {
            finding.validate()?;
        }
        findings.sort_by(|left, right| {
            (left.code(), left.value_digest().as_str())
                .cmp(&(right.code(), right.value_digest().as_str()))
        });
        if findings
            .windows(2)
            .any(|pair| pair[0].code() == pair[1].code())
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        let canonical = attestation_canonical_value(
            backend,
            &backend_version,
            &supported_controls,
            image_digest.as_ref(),
            generation,
            &findings,
        );
        let attestation_digest = domain_digest(
            BACKEND_ATTESTATION_DOMAIN_V1,
            &canonical_bytes(&canonical).map_err(|_| {
                SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable)
            })?,
        )
        .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable))?;
        Ok(Self {
            schema_revision: 1,
            backend,
            backend_version,
            supported_controls,
            image_digest,
            generation,
            findings,
            attestation_digest,
        })
    }

    pub const fn backend(&self) -> BackendKind {
        self.backend
    }
    pub fn backend_version(&self) -> &str {
        &self.backend_version
    }
    pub fn supported_controls(&self) -> &CapabilitySet {
        &self.supported_controls
    }
    pub const fn generation(&self) -> BackendGeneration {
        self.generation
    }
    pub fn findings(&self) -> &[BackendFinding] {
        &self.findings
    }
    pub fn attestation_digest(&self) -> &SecurityDigest {
        &self.attestation_digest
    }
    pub const fn schema_revision(&self) -> u16 {
        self.schema_revision
    }
    pub fn image_digest(&self) -> Option<&SecurityDigest> {
        self.image_digest.as_ref()
    }

    pub fn verify_plan(&self, plan: &SandboxExecutionPlan) -> Result<(), SandboxRuntimeError> {
        let recomputed = domain_digest(
            BACKEND_ATTESTATION_DOMAIN_V1,
            &canonical_bytes(&attestation_canonical_value(
                self.backend,
                &self.backend_version,
                &self.supported_controls,
                self.image_digest.as_ref(),
                self.generation,
                &self.findings,
            ))
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::ExecutionPlanStale))?,
        )
        .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::ExecutionPlanStale))?;
        if recomputed != self.attestation_digest
            || self.backend != plan.backend()
            || self.backend_version != plan.backend_version()
            || self.attestation_digest != *plan.backend_attestation_digest()
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }
        if !self
            .supported_controls
            .is_superset(plan.required_controls())
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::CapabilityMismatch,
            ));
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SandboxAttestationWire {
    schema_revision: u16,
    backend: BackendKind,
    backend_version: String,
    supported_controls: CapabilitySet,
    image_digest: Option<SecurityDigest>,
    generation: BackendGeneration,
    findings: BoundedVec<BackendFinding, 64>,
    attestation_digest: SecurityDigest,
}

impl SandboxAttestation {
    pub fn from_json_slice(bytes: &[u8]) -> Result<Self, SandboxRuntimeError> {
        if bytes.len() > MAX_PERSISTED_JSON_BYTES {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        let wire = serde_json::from_slice::<SandboxAttestationWire>(bytes)
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable))?;
        if wire.schema_revision != 1 {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        let restored = Self::new(
            wire.backend,
            wire.backend_version,
            wire.supported_controls,
            wire.image_digest,
            wire.generation,
            wire.findings.0,
        )?;
        if restored.attestation_digest != wire.attestation_digest {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        Ok(restored)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PreparedResourceBinding {
    approved: ResourceBinding,
    handle_token: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreparedResourceBindingWire {
    approved: ResourceBinding,
    handle_token: String,
}

impl<'de> Deserialize<'de> for PreparedResourceBinding {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = PreparedResourceBindingWire::deserialize(deserializer)?;
        wire.approved.validate().map_err(serde::de::Error::custom)?;
        Self::new(wire.approved, wire.handle_token).map_err(serde::de::Error::custom)
    }
}

impl PreparedResourceBinding {
    pub fn new(
        approved: ResourceBinding,
        handle_token: impl Into<String>,
    ) -> Result<Self, SandboxRuntimeError> {
        let handle_token = handle_token.into();
        if !valid_opaque(&handle_token, 256) {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ResourceIdentityChanged,
            ));
        }
        Ok(Self {
            approved,
            handle_token,
        })
    }

    pub fn approved(&self) -> &ResourceBinding {
        &self.approved
    }
    pub fn handle_token(&self) -> &str {
        &self.handle_token
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivationBinding {
    execution_mode: ExecutionMode,
    request_digest: SecurityDigest,
    max_output_bytes: u64,
    process_session_ttl_seconds: Option<u64>,
}

impl ActivationBinding {
    pub const fn execution_mode(&self) -> ExecutionMode {
        self.execution_mode
    }
    pub fn request_digest(&self) -> &SecurityDigest {
        &self.request_digest
    }
    pub const fn max_output_bytes(&self) -> u64 {
        self.max_output_bytes
    }
    pub const fn process_session_ttl_seconds(&self) -> Option<u64> {
        self.process_session_ttl_seconds
    }
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct PreparedSandboxEvidence {
    schema_revision: u16,
    lease_id: SandboxLeaseId,
    execution_id: ExecutionIdentity,
    backend: BackendKind,
    activation: ActivationBinding,
    execution_plan_digest: SecurityDigest,
    attestation_digest: SecurityDigest,
    backend_generation: BackendGeneration,
    nonce: LeaseNonce,
    owner_token: LeaseOwnerToken,
    artifact_identity: SandboxArtifactIdentity,
    backend_findings: Vec<BackendFinding>,
    prepared_resources: Vec<PreparedResourceBinding>,
}

impl fmt::Debug for PreparedSandboxEvidence {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PreparedSandboxEvidence")
            .field("schema_revision", &self.schema_revision)
            .field("lease_id", &self.lease_id)
            .field("execution_id", &self.execution_id)
            .field("backend", &self.backend)
            .field("activation", &self.activation)
            .field("execution_plan_digest", &self.execution_plan_digest)
            .field("attestation_digest", &self.attestation_digest)
            .field("backend_generation", &self.backend_generation)
            .field("nonce", &self.nonce)
            .field("owner_token", &"[REDACTED]")
            .field("artifact_identity", &self.artifact_identity)
            .field("backend_finding_count", &self.backend_findings.len())
            .field("prepared_resource_count", &self.prepared_resources.len())
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct PreparedEvidenceRecord {
    bytes: Vec<u8>,
    persistence_digest: SecurityDigest,
}

impl fmt::Debug for PreparedEvidenceRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PreparedEvidenceRecord")
            .field("bytes_len", &self.bytes.len())
            .field("persistence_digest", &self.persistence_digest)
            .finish()
    }
}

impl PreparedEvidenceRecord {
    pub(crate) fn from_opaque_json_bytes(bytes: Vec<u8>) -> Result<Self, SandboxRuntimeError> {
        if bytes.len() > MAX_PERSISTED_JSON_BYTES
            || !matches!(
                serde_json::from_slice::<serde_json::Value>(&bytes),
                Ok(serde_json::Value::Object(_))
            )
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        let persistence_digest = raw_digest(&bytes);
        Ok(Self {
            bytes,
            persistence_digest,
        })
    }

    pub fn from_persisted_parts(
        bytes: Vec<u8>,
        expected_digest: &SecurityDigest,
    ) -> Result<Self, SandboxRuntimeError> {
        if bytes.len() > MAX_PERSISTED_JSON_BYTES || raw_digest(&bytes) != *expected_digest {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        Ok(Self {
            bytes,
            persistence_digest: expected_digest.clone(),
        })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn persistence_digest(&self) -> &SecurityDigest {
        &self.persistence_digest
    }

    pub fn restore_reconcile_request(
        &self,
        expected_execution_id: &ExecutionIdentity,
        expected_execution_plan_digest: &SecurityDigest,
        expected_nonce: &LeaseNonce,
        expected_owner_token: &LeaseOwnerToken,
    ) -> Result<ReconcileRequest, SandboxRuntimeError> {
        if self.bytes.len() > MAX_PERSISTED_JSON_BYTES
            || raw_digest(&self.bytes) != self.persistence_digest
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        let wire = serde_json::from_slice::<PreparedSandboxEvidenceWire>(&self.bytes)
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::LeaseStateInvalid))?;
        let mut evidence = PreparedSandboxEvidence {
            schema_revision: wire.schema_revision,
            lease_id: wire.lease_id,
            execution_id: wire.execution_id,
            backend: wire.backend,
            activation: wire.activation,
            execution_plan_digest: wire.execution_plan_digest,
            attestation_digest: wire.attestation_digest,
            backend_generation: wire.backend_generation,
            nonce: wire.nonce,
            owner_token: wire.owner_token,
            artifact_identity: wire.artifact_identity,
            backend_findings: wire.backend_findings.0,
            prepared_resources: wire.prepared_resources.0,
        };
        evidence.validate_persisted()?;
        if evidence.execution_id != *expected_execution_id
            || evidence.execution_plan_digest != *expected_execution_plan_digest
            || evidence.nonce != *expected_nonce
            || evidence.owner_token != *expected_owner_token
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }
        Ok(ReconcileRequest::from_evidence(&evidence))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreparedSandboxEvidenceWire {
    schema_revision: u16,
    lease_id: SandboxLeaseId,
    execution_id: ExecutionIdentity,
    backend: BackendKind,
    activation: ActivationBinding,
    execution_plan_digest: SecurityDigest,
    attestation_digest: SecurityDigest,
    backend_generation: BackendGeneration,
    nonce: LeaseNonce,
    owner_token: LeaseOwnerToken,
    artifact_identity: SandboxArtifactIdentity,
    backend_findings: BoundedVec<BackendFinding, 64>,
    prepared_resources: BoundedVec<PreparedResourceBinding, 64>,
}

impl PreparedSandboxEvidence {
    /// Restores persisted evidence only when it is still bound to an independently
    /// trusted execution plan and attestation. There is deliberately no ambient
    /// `Deserialize` implementation for this authority-bearing type.
    pub fn from_json_slice(
        bytes: &[u8],
        expected_persistence_digest: &SecurityDigest,
        plan: &SandboxExecutionPlan,
        attestation: &SandboxAttestation,
        expected_owner: &ReconcileRequest,
    ) -> Result<Self, SandboxRuntimeError> {
        if bytes.len() > MAX_PERSISTED_JSON_BYTES {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        if raw_digest(bytes) != *expected_persistence_digest {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        attestation.verify_plan(plan)?;
        let wire = serde_json::from_slice::<PreparedSandboxEvidenceWire>(bytes)
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::LeaseStateInvalid))?;
        let mut evidence = Self {
            schema_revision: wire.schema_revision,
            lease_id: wire.lease_id,
            execution_id: wire.execution_id,
            backend: wire.backend,
            activation: wire.activation,
            execution_plan_digest: wire.execution_plan_digest,
            attestation_digest: wire.attestation_digest,
            backend_generation: wire.backend_generation,
            nonce: wire.nonce,
            owner_token: wire.owner_token,
            artifact_identity: wire.artifact_identity,
            backend_findings: wire.backend_findings.0,
            prepared_resources: wire.prepared_resources.0,
        };
        evidence.validate_persisted()?;
        let expected_activation = ActivationBinding {
            execution_mode: plan.process().mode,
            request_digest: plan.request_identity().request_digest().clone(),
            max_output_bytes: plan.resources().max_output_bytes(),
            process_session_ttl_seconds: plan.process_session_ttl_seconds(),
        };
        if evidence.execution_id != *plan.execution_id()
            || evidence.backend != plan.backend()
            || evidence.activation != expected_activation
            || evidence.execution_plan_digest != *plan.execution_plan_digest()
            || evidence.attestation_digest != *attestation.attestation_digest()
            || evidence.backend_generation != attestation.generation()
            || evidence.execution_id != expected_owner.execution_id
            || evidence.lease_id != expected_owner.lease_id
            || evidence.backend != expected_owner.backend
            || evidence.backend_generation != expected_owner.backend_generation
            || evidence.nonce != expected_owner.nonce
            || evidence.owner_token != expected_owner.owner_token
            || evidence.artifact_identity != expected_owner.artifact_identity
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }
        validate_prepared_resources(plan, &mut evidence.prepared_resources)?;
        Ok(evidence)
    }

    pub fn new(
        plan: &SandboxExecutionPlan,
        attestation: &SandboxAttestation,
        prepare: SandboxPrepareRequest,
        artifact_identity: SandboxArtifactIdentity,
        mut prepared_findings: Vec<BackendFinding>,
        mut prepared_resources: Vec<PreparedResourceBinding>,
    ) -> Result<Self, SandboxRuntimeError> {
        attestation.verify_plan(plan)?;
        if prepared_findings.len() > 64 || prepared_resources.len() > 64 {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ResourceIdentityChanged,
            ));
        }
        for finding in &prepared_findings {
            finding.validate()?;
        }
        prepared_findings.sort_by(|left, right| {
            (left.code(), left.value_digest().as_str())
                .cmp(&(right.code(), right.value_digest().as_str()))
        });
        if prepared_findings
            .windows(2)
            .any(|pair| pair[0].code() == pair[1].code())
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        validate_prepared_resources(plan, &mut prepared_resources)?;
        let evidence = Self {
            schema_revision: 1,
            lease_id: prepare.lease_id,
            execution_id: plan.execution_id().clone(),
            backend: plan.backend(),
            activation: ActivationBinding {
                execution_mode: plan.process().mode,
                request_digest: plan.request_identity().request_digest().clone(),
                max_output_bytes: plan.resources().max_output_bytes(),
                process_session_ttl_seconds: plan.process_session_ttl_seconds(),
            },
            execution_plan_digest: plan.execution_plan_digest().clone(),
            attestation_digest: attestation.attestation_digest().clone(),
            backend_generation: attestation.generation(),
            nonce: prepare.nonce,
            owner_token: prepare.owner_token,
            artifact_identity,
            backend_findings: prepared_findings,
            prepared_resources,
        };
        let size = serde_json::to_vec(&evidence)
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::LeaseStateInvalid))?
            .len();
        if size > 65_536 {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        Ok(evidence)
    }

    pub fn execution_id(&self) -> &ExecutionIdentity {
        &self.execution_id
    }
    pub fn persistence_digest(&self) -> Result<SecurityDigest, SandboxRuntimeError> {
        Ok(self.persistence_record()?.persistence_digest)
    }
    pub fn persistence_record(&self) -> Result<PreparedEvidenceRecord, SandboxRuntimeError> {
        let bytes = serde_json::to_vec(self)
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::LeaseStateInvalid))?;
        if bytes.len() > MAX_PERSISTED_JSON_BYTES {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        let persistence_digest = raw_digest(&bytes);
        Ok(PreparedEvidenceRecord {
            bytes,
            persistence_digest,
        })
    }
    pub fn execution_plan_digest(&self) -> &SecurityDigest {
        &self.execution_plan_digest
    }
    pub fn attestation_digest(&self) -> &SecurityDigest {
        &self.attestation_digest
    }
    pub fn lease_id(&self) -> &SandboxLeaseId {
        &self.lease_id
    }
    pub fn prepared_resources(&self) -> &[PreparedResourceBinding] {
        &self.prepared_resources
    }
    pub const fn schema_revision(&self) -> u16 {
        self.schema_revision
    }
    pub const fn backend(&self) -> BackendKind {
        self.backend
    }
    pub fn activation(&self) -> &ActivationBinding {
        &self.activation
    }
    pub const fn backend_generation(&self) -> BackendGeneration {
        self.backend_generation
    }
    pub fn nonce(&self) -> &LeaseNonce {
        &self.nonce
    }
    pub fn owner_token(&self) -> &LeaseOwnerToken {
        &self.owner_token
    }
    pub fn artifact_identity(&self) -> &SandboxArtifactIdentity {
        &self.artifact_identity
    }
    pub fn backend_findings(&self) -> &[BackendFinding] {
        &self.backend_findings
    }

    pub fn revalidate_resources(
        &self,
        observed: &[ResourceBinding],
    ) -> Result<(), SandboxRuntimeError> {
        let mut expected = self
            .prepared_resources
            .iter()
            .map(|resource| resource.approved.clone())
            .collect::<Vec<_>>();
        let mut observed = observed.to_vec();
        sort_bindings(&mut expected)?;
        sort_bindings(&mut observed)?;
        if expected != observed {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ResourceIdentityChanged,
            ));
        }
        Ok(())
    }

    fn validate_persisted(&mut self) -> Result<(), SandboxRuntimeError> {
        if self.schema_revision != 1
            || !matches!(
                self.backend,
                BackendKind::Docker | BackendKind::WindowsNative | BackendKind::LinuxNative
            )
            || self.backend_findings.len() > 64
            || self.prepared_resources.len() > 64
            || !(1..=MAX_OUTPUT_BYTES as u64).contains(&self.activation.max_output_bytes)
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        match self.activation.execution_mode {
            ExecutionMode::OneShot if self.activation.process_session_ttl_seconds.is_some() => {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::LeaseStateInvalid,
                ));
            }
            ExecutionMode::ProcessSession
                if !matches!(
                    self.activation.process_session_ttl_seconds,
                    Some(1..=28_800)
                ) =>
            {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::LeaseStateInvalid,
                ));
            }
            _ => {}
        }
        for finding in &self.backend_findings {
            finding.validate()?;
        }
        self.backend_findings.sort_by(|left, right| {
            (left.code(), left.value_digest().as_str())
                .cmp(&(right.code(), right.value_digest().as_str()))
        });
        if self
            .backend_findings
            .windows(2)
            .any(|pair| pair[0].code() == pair[1].code())
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        self.prepared_resources.sort_by(|left, right| {
            binding_bytes(&left.approved).cmp(&binding_bytes(&right.approved))
        });
        let approved = self
            .prepared_resources
            .iter()
            .map(|resource| resource.approved.clone())
            .collect::<Vec<_>>();
        let handles = self
            .prepared_resources
            .iter()
            .map(|resource| resource.handle_token.as_str())
            .collect::<BTreeSet<_>>();
        if approved.windows(2).any(|pair| pair[0] == pair[1])
            || handles.len() != self.prepared_resources.len()
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ResourceIdentityChanged,
            ));
        }
        if serde_json::to_vec(self)
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::LeaseStateInvalid))?
            .len()
            > 65_536
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        Ok(())
    }
}

fn validate_prepared_resources(
    plan: &SandboxExecutionPlan,
    prepared: &mut [PreparedResourceBinding],
) -> Result<(), SandboxRuntimeError> {
    let mut expected = plan
        .approved_resource_bindings()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    sort_bindings(&mut expected)?;
    prepared
        .sort_by(|left, right| binding_bytes(&left.approved).cmp(&binding_bytes(&right.approved)));
    let approved = prepared
        .iter()
        .map(|resource| resource.approved.clone())
        .collect::<Vec<_>>();
    let handles = prepared
        .iter()
        .map(|resource| resource.handle_token.as_str())
        .collect::<BTreeSet<_>>();
    if approved != expected || handles.len() != prepared.len() {
        return Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::ResourceIdentityChanged,
        ));
    }
    Ok(())
}

fn sort_bindings(bindings: &mut [ResourceBinding]) -> Result<(), SandboxRuntimeError> {
    bindings.sort_by_key(binding_bytes);
    if bindings.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::ResourceIdentityChanged,
        ));
    }
    Ok(())
}

fn binding_bytes(binding: &ResourceBinding) -> Vec<u8> {
    canonical_bytes(&binding.to_canonical_value())
        .expect("validated resource binding canonicalizes")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxLeaseState {
    Prepared,
    Starting,
    Running,
    Terminated,
}

#[derive(Debug)]
pub struct SandboxLease {
    lease_id: SandboxLeaseId,
    backend: BackendKind,
    prepared_evidence: PreparedSandboxEvidence,
    state: SandboxLeaseState,
}

impl SandboxLease {
    pub fn prepared(evidence: PreparedSandboxEvidence) -> Self {
        Self {
            lease_id: evidence.lease_id.clone(),
            backend: evidence.backend,
            prepared_evidence: evidence,
            state: SandboxLeaseState::Prepared,
        }
    }

    pub const fn state(&self) -> SandboxLeaseState {
        self.state
    }
    pub fn prepared_evidence(&self) -> &PreparedSandboxEvidence {
        &self.prepared_evidence
    }
    pub const fn backend(&self) -> BackendKind {
        self.backend
    }
    pub fn lease_id(&self) -> &SandboxLeaseId {
        &self.lease_id
    }

    pub fn authorize_activation(
        &mut self,
        mode: ExecutionMode,
        request: &SandboxExecRequest,
    ) -> Result<(), SandboxRuntimeError> {
        if self.state != SandboxLeaseState::Prepared {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        if mode != self.prepared_evidence.activation.execution_mode
            || request.request_digest != self.prepared_evidence.activation.request_digest
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }
        if request.max_output_bytes > self.prepared_evidence.activation.max_output_bytes {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::OutputLimitExceeded,
            ));
        }
        self.state = SandboxLeaseState::Starting;
        Ok(())
    }

    pub fn mark_running(&mut self) -> Result<(), SandboxRuntimeError> {
        if self.state != SandboxLeaseState::Starting {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        self.state = SandboxLeaseState::Running;
        Ok(())
    }

    pub fn mark_terminated(&mut self) -> SandboxTermination {
        if self.state == SandboxLeaseState::Terminated {
            SandboxTermination::AlreadyTerminated
        } else {
            self.state = SandboxLeaseState::Terminated;
            SandboxTermination::Terminated
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxExecRequest {
    argv: Vec<String>,
    stdin: Vec<u8>,
    max_output_bytes: u64,
    request_digest: SecurityDigest,
}

impl SandboxExecRequest {
    pub fn new(
        argv: Vec<String>,
        stdin: Vec<u8>,
        max_output_bytes: u64,
    ) -> Result<Self, SandboxRuntimeError> {
        if stdin.len() > MIB || !(1..=MAX_OUTPUT_BYTES as u64).contains(&max_output_bytes) {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::OutputLimitExceeded,
            ));
        }
        let stdin_digest = raw_digest(&stdin);
        let identity =
            SandboxRequestIdentity::from_normalized(&argv, stdin_digest, stdin.len() as u64)
                .map_err(|_| {
                    SandboxRuntimeError::from_code(SandboxErrorCode::ExecutionPlanStale)
                })?;
        Ok(Self {
            argv,
            stdin,
            max_output_bytes,
            request_digest: identity.request_digest().clone(),
        })
    }

    pub fn request_digest(&self) -> &SecurityDigest {
        &self.request_digest
    }
    pub fn argv(&self) -> &[String] {
        &self.argv
    }
    pub fn stdin(&self) -> &[u8] {
        &self.stdin
    }
    pub const fn max_output_bytes(&self) -> u64 {
        self.max_output_bytes
    }

    pub fn to_persistence_json(&self) -> anyhow::Result<String> {
        #[derive(Serialize)]
        struct Wire<'a> {
            persistence_schema_revision: u16,
            argv: &'a [String],
            stdin: &'a [u8],
            max_output_bytes: u64,
            request_digest: &'a SecurityDigest,
        }
        Ok(serde_json::to_string(&Wire {
            persistence_schema_revision: 1,
            argv: &self.argv,
            stdin: &self.stdin,
            max_output_bytes: self.max_output_bytes,
            request_digest: &self.request_digest,
        })?)
    }

    pub fn from_persistence_json(json: &str) -> anyhow::Result<Self> {
        if json.len() > 2 * MIB {
            anyhow::bail!("persisted sandbox exec request exceeds size ceiling");
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            persistence_schema_revision: u16,
            argv: Vec<String>,
            stdin: Vec<u8>,
            max_output_bytes: u64,
            request_digest: SecurityDigest,
        }
        let wire: Wire = serde_json::from_str(json)?;
        if wire.persistence_schema_revision != 1 {
            anyhow::bail!("sandbox exec request persistence schema revision must be 1");
        }
        let rebuilt = Self::new(wire.argv, wire.stdin, wire.max_output_bytes)
            .map_err(|err| anyhow::anyhow!("sandbox exec request invalid: {err}"))?;
        if rebuilt.request_digest != wire.request_digest {
            anyhow::bail!("persisted sandbox exec request digest mismatch");
        }
        Ok(rebuilt)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxExecResult {
    exit_code: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    truncated: bool,
    redacted_secret_count: usize,
    timed_out: bool,
    interrupted: bool,
}

impl SandboxExecResult {
    pub fn new(
        exit_code: i32,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
        truncated: bool,
        authorized_max_output_bytes: u64,
    ) -> Result<Self, SandboxRuntimeError> {
        let total = stdout
            .len()
            .checked_add(stderr.len())
            .ok_or_else(|| SandboxRuntimeError::from_code(SandboxErrorCode::OutputLimitExceeded))?;
        if !(1..=MAX_OUTPUT_BYTES as u64).contains(&authorized_max_output_bytes)
            || total as u64 > authorized_max_output_bytes
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::OutputLimitExceeded,
            ));
        }
        Ok(Self {
            exit_code,
            stdout,
            stderr,
            truncated,
            redacted_secret_count: 0,
            timed_out: false,
            interrupted: false,
        })
    }

    pub const fn with_redacted_secret_count(mut self, count: usize) -> Self {
        self.redacted_secret_count = count;
        self
    }

    pub const fn with_timed_out(mut self, timed_out: bool) -> Self {
        self.timed_out = timed_out;
        self
    }

    pub const fn with_interrupted(mut self, interrupted: bool) -> Self {
        self.interrupted = interrupted;
        self
    }

    pub const fn exit_code(&self) -> i32 {
        self.exit_code
    }
    pub fn stdout(&self) -> &[u8] {
        &self.stdout
    }
    pub fn stderr(&self) -> &[u8] {
        &self.stderr
    }
    pub const fn truncated(&self) -> bool {
        self.truncated
    }
    pub const fn redacted_secret_count(&self) -> usize {
        self.redacted_secret_count
    }
    pub const fn timed_out(&self) -> bool {
        self.timed_out
    }
    pub const fn interrupted(&self) -> bool {
        self.interrupted
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessSessionHandle {
    session_id: ProcessSessionId,
    lease_id: SandboxLeaseId,
    execution_plan_digest: SecurityDigest,
    request_digest: SecurityDigest,
    backend_identity: String,
    created_at: OffsetDateTime,
    expires_at: OffsetDateTime,
    max_exchange_bytes: u64,
    max_reply_bytes: u64,
}

impl ProcessSessionHandle {
    #[allow(clippy::too_many_arguments)]
    pub fn from_running_lease(
        session_id: ProcessSessionId,
        lease: &SandboxLease,
        backend_identity: String,
        created_at: OffsetDateTime,
        max_exchange_bytes: u64,
        max_reply_bytes: u64,
    ) -> Result<Self, SandboxRuntimeError> {
        let evidence = &lease.prepared_evidence;
        if lease.state != SandboxLeaseState::Running
            || evidence.activation.execution_mode != ExecutionMode::ProcessSession
            || !valid_opaque(&backend_identity, 256)
            || !(1..=evidence.activation.max_output_bytes).contains(&max_reply_bytes)
            || !(1..=MIB as u64).contains(&max_exchange_bytes)
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        let ttl = evidence
            .activation
            .process_session_ttl_seconds
            .ok_or_else(|| SandboxRuntimeError::from_code(SandboxErrorCode::LeaseStateInvalid))?;
        let expires_at = created_at
            .checked_add(Duration::seconds(ttl as i64))
            .ok_or_else(|| SandboxRuntimeError::from_code(SandboxErrorCode::LeaseStateInvalid))?;
        Ok(Self {
            session_id,
            lease_id: lease.lease_id.clone(),
            execution_plan_digest: evidence.execution_plan_digest.clone(),
            request_digest: evidence.activation.request_digest.clone(),
            backend_identity,
            created_at,
            expires_at,
            max_exchange_bytes,
            max_reply_bytes,
        })
    }

    pub fn expires_at(&self) -> OffsetDateTime {
        self.expires_at
    }
    pub fn session_id(&self) -> &ProcessSessionId {
        &self.session_id
    }
    pub fn lease_id(&self) -> &SandboxLeaseId {
        &self.lease_id
    }
    pub fn execution_plan_digest(&self) -> &SecurityDigest {
        &self.execution_plan_digest
    }
    pub fn request_digest(&self) -> &SecurityDigest {
        &self.request_digest
    }
    pub fn backend_identity(&self) -> &str {
        &self.backend_identity
    }
    pub fn created_at(&self) -> OffsetDateTime {
        self.created_at
    }

    pub fn allows_exchange(
        &self,
        exchange: &BoundedStdioExchange,
        now: OffsetDateTime,
    ) -> Result<(), SandboxRuntimeError> {
        if now >= self.expires_at {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::SessionExpired,
            ));
        }
        if exchange.payload.len() as u64 > self.max_exchange_bytes
            || exchange.max_reply_bytes > self.max_reply_bytes
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::OutputLimitExceeded,
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundedStdioExchange {
    payload: Vec<u8>,
    timeout_ms: u64,
    max_reply_bytes: u64,
}

impl BoundedStdioExchange {
    pub fn new(
        payload: Vec<u8>,
        timeout_ms: u64,
        max_reply_bytes: u64,
    ) -> Result<Self, SandboxRuntimeError> {
        if payload.len() > MIB
            || timeout_ms == 0
            || !(1..=MAX_OUTPUT_BYTES as u64).contains(&max_reply_bytes)
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::OutputLimitExceeded,
            ));
        }
        Ok(Self {
            payload,
            timeout_ms,
            max_reply_bytes,
        })
    }
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
    pub const fn timeout_ms(&self) -> u64 {
        self.timeout_ms
    }
    pub const fn max_reply_bytes(&self) -> u64 {
        self.max_reply_bytes
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundedStdioReply {
    payload: Vec<u8>,
    truncated: bool,
}

impl BoundedStdioReply {
    pub fn new(
        payload: Vec<u8>,
        truncated: bool,
        authorized_max_reply_bytes: u64,
    ) -> Result<Self, SandboxRuntimeError> {
        if !(1..=MAX_OUTPUT_BYTES as u64).contains(&authorized_max_reply_bytes)
            || payload.len() as u64 > authorized_max_reply_bytes
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::OutputLimitExceeded,
            ));
        }
        Ok(Self { payload, truncated })
    }
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
    pub const fn truncated(&self) -> bool {
        self.truncated
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxTermination {
    Terminated,
    AlreadyTerminated,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct ReconcileRequest {
    schema_revision: u16,
    execution_id: ExecutionIdentity,
    lease_id: SandboxLeaseId,
    backend: BackendKind,
    backend_generation: BackendGeneration,
    nonce: LeaseNonce,
    owner_token: LeaseOwnerToken,
    artifact_identity: SandboxArtifactIdentity,
}

impl fmt::Debug for ReconcileRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ReconcileRequest")
            .field("schema_revision", &self.schema_revision)
            .field("execution_id", &self.execution_id)
            .field("lease_id", &self.lease_id)
            .field("backend", &self.backend)
            .field("backend_generation", &self.backend_generation)
            .field("nonce", &self.nonce)
            .field("owner_token", &"[REDACTED]")
            .field("artifact_identity", &self.artifact_identity)
            .finish()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReconcileRequestWire {
    schema_revision: u16,
    execution_id: ExecutionIdentity,
    lease_id: SandboxLeaseId,
    backend: BackendKind,
    backend_generation: BackendGeneration,
    nonce: LeaseNonce,
    owner_token: LeaseOwnerToken,
    artifact_identity: SandboxArtifactIdentity,
}

impl<'de> Deserialize<'de> for ReconcileRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = ReconcileRequestWire::deserialize(deserializer)?;
        if wire.schema_revision != 1
            || !matches!(
                wire.backend,
                BackendKind::Docker | BackendKind::WindowsNative | BackendKind::LinuxNative
            )
        {
            return Err(serde::de::Error::custom("invalid reconcile request"));
        }
        Ok(Self {
            schema_revision: 1,
            execution_id: wire.execution_id,
            lease_id: wire.lease_id,
            backend: wire.backend,
            backend_generation: wire.backend_generation,
            nonce: wire.nonce,
            owner_token: wire.owner_token,
            artifact_identity: wire.artifact_identity,
        })
    }
}

impl ReconcileRequest {
    pub fn from_evidence(evidence: &PreparedSandboxEvidence) -> Self {
        Self {
            schema_revision: 1,
            execution_id: evidence.execution_id.clone(),
            lease_id: evidence.lease_id.clone(),
            backend: evidence.backend,
            backend_generation: evidence.backend_generation,
            nonce: evidence.nonce.clone(),
            owner_token: evidence.owner_token.clone(),
            artifact_identity: evidence.artifact_identity.clone(),
        }
    }
    pub fn execution_id(&self) -> &ExecutionIdentity {
        &self.execution_id
    }
    pub fn lease_id(&self) -> &SandboxLeaseId {
        &self.lease_id
    }
    pub const fn backend(&self) -> BackendKind {
        self.backend
    }
    pub const fn backend_generation(&self) -> BackendGeneration {
        self.backend_generation
    }
    pub fn nonce(&self) -> &LeaseNonce {
        &self.nonce
    }
    pub fn owner_token(&self) -> &LeaseOwnerToken {
        &self.owner_token
    }
    pub fn artifact_identity(&self) -> &SandboxArtifactIdentity {
        &self.artifact_identity
    }
}

pub const MAX_STARTUP_RECONCILE_ENTRIES: usize = 256;

#[derive(Clone)]
pub struct StartupRecoveryEntry {
    execution_id: ExecutionIdentity,
    claim: Option<ReconcileRequest>,
}

impl fmt::Debug for StartupRecoveryEntry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("StartupRecoveryEntry")
            .field("execution_id", &self.execution_id)
            .field("claim", &self.claim)
            .finish()
    }
}

impl StartupRecoveryEntry {
    pub fn intent(execution_id: ExecutionIdentity) -> Self {
        Self {
            execution_id,
            claim: None,
        }
    }

    pub fn claimed(claim: ReconcileRequest) -> Self {
        Self {
            execution_id: claim.execution_id().clone(),
            claim: Some(claim),
        }
    }

    pub fn execution_id(&self) -> &ExecutionIdentity {
        &self.execution_id
    }

    pub fn claim(&self) -> Option<&ReconcileRequest> {
        self.claim.as_ref()
    }
}

#[derive(Clone)]
pub struct SandboxStartupReconcileRequest {
    entries: Vec<StartupRecoveryEntry>,
    sweep_unclaimed: bool,
}

impl fmt::Debug for SandboxStartupReconcileRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SandboxStartupReconcileRequest")
            .field("entries", &self.entries)
            .field("sweep_unclaimed", &self.sweep_unclaimed)
            .finish()
    }
}

impl SandboxStartupReconcileRequest {
    pub fn new(entries: Vec<StartupRecoveryEntry>) -> Result<Self, SandboxRuntimeError> {
        if entries.len() > MAX_STARTUP_RECONCILE_ENTRIES {
            return Err(reconcile_contract_error());
        }
        let mut execution_ids = BTreeSet::new();
        let mut lease_ids = BTreeSet::new();
        let mut artifact_identities = BTreeSet::new();
        for entry in &entries {
            if !execution_ids.insert(entry.execution_id.to_string()) {
                return Err(reconcile_contract_error());
            }
            if let Some(claim) = &entry.claim {
                if claim.execution_id != entry.execution_id
                    || !lease_ids.insert(claim.lease_id.to_string())
                    || !artifact_identities.insert(claim.artifact_identity.as_str().to_owned())
                {
                    return Err(reconcile_contract_error());
                }
            }
        }
        Ok(Self { entries, sweep_unclaimed: true })
    }

    /// A partial inventory authorizes reconciliation of its claims only.
    pub fn claims_only(mut self) -> Self {
        self.sweep_unclaimed = false;
        self
    }

    pub fn sweep_unclaimed(&self) -> bool {
        self.sweep_unclaimed
    }

    pub fn entries(&self) -> &[StartupRecoveryEntry] {
        &self.entries
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupClaimDisposition {
    NotFound,
    Terminated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupClaimOutcome {
    execution_id: ExecutionIdentity,
    disposition: StartupClaimDisposition,
}

impl StartupClaimOutcome {
    pub fn new(execution_id: ExecutionIdentity, disposition: StartupClaimDisposition) -> Self {
        Self {
            execution_id,
            disposition,
        }
    }

    pub fn execution_id(&self) -> &ExecutionIdentity {
        &self.execution_id
    }

    pub const fn disposition(&self) -> StartupClaimDisposition {
        self.disposition
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxStartupReconcileReport {
    claim_outcomes: Vec<StartupClaimOutcome>,
    discovered_container_count: u64,
    discovered_filesystem_count: u64,
    disposed_unclaimed_container_count: u64,
    disposed_unclaimed_filesystem_count: u64,
}

impl SandboxStartupReconcileReport {
    pub fn new(
        request: &SandboxStartupReconcileRequest,
        claim_outcomes: Vec<StartupClaimOutcome>,
        discovered_container_count: u64,
        discovered_filesystem_count: u64,
        disposed_unclaimed_container_count: u64,
        disposed_unclaimed_filesystem_count: u64,
    ) -> Result<Self, SandboxRuntimeError> {
        let claimed_ids = request
            .entries
            .iter()
            .filter(|entry| entry.claim.is_some())
            .map(|entry| entry.execution_id.to_string())
            .collect::<BTreeSet<_>>();
        let outcome_ids = claim_outcomes
            .iter()
            .map(|outcome| outcome.execution_id.to_string())
            .collect::<BTreeSet<_>>();
        let total_discovered = discovered_container_count
            .checked_add(discovered_filesystem_count)
            .filter(|total| *total <= MAX_SAFE_COUNTER);
        let total_disposed = disposed_unclaimed_container_count
            .checked_add(disposed_unclaimed_filesystem_count)
            .filter(|total| *total <= MAX_SAFE_COUNTER);
        if claim_outcomes.len() != claimed_ids.len()
            || outcome_ids != claimed_ids
            || total_discovered.is_none()
            || total_disposed.is_none()
            || disposed_unclaimed_container_count > discovered_container_count
            || disposed_unclaimed_filesystem_count > discovered_filesystem_count
            || (!request.sweep_unclaimed && total_disposed != Some(0))
        {
            return Err(reconcile_contract_error());
        }
        Ok(Self {
            claim_outcomes,
            discovered_container_count,
            discovered_filesystem_count,
            disposed_unclaimed_container_count,
            disposed_unclaimed_filesystem_count,
        })
    }

    pub fn claim_outcomes(&self) -> &[StartupClaimOutcome] {
        &self.claim_outcomes
    }

    pub const fn discovered_container_count(&self) -> u64 {
        self.discovered_container_count
    }

    pub const fn discovered_filesystem_count(&self) -> u64 {
        self.discovered_filesystem_count
    }

    pub const fn disposed_unclaimed_container_count(&self) -> u64 {
        self.disposed_unclaimed_container_count
    }

    pub const fn disposed_unclaimed_filesystem_count(&self) -> u64 {
        self.disposed_unclaimed_filesystem_count
    }
}

fn reconcile_contract_error() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::ReconcileFailed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReconcileOutcome {
    NotFound,
    Prepared,
    Running,
    Terminated,
    IdentityMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendHealth {
    Ready(SandboxAttestation),
    Unavailable(SandboxRuntimeError),
}

impl BackendHealth {
    pub const fn is_ready(&self) -> bool {
        matches!(self, Self::Ready(_))
    }
}

fn attestation_canonical_value(
    backend: BackendKind,
    backend_version: &str,
    supported_controls: &CapabilitySet,
    image_digest: Option<&SecurityDigest>,
    generation: BackendGeneration,
    findings: &[BackendFinding],
) -> CanonicalJsonValue {
    let mut fields = vec![
        ("backend", string(backend.as_str())),
        ("backend_version", string(backend_version)),
        ("generation", integer(generation.value())),
        (
            "findings",
            CanonicalJsonValue::Array(
                findings
                    .iter()
                    .map(BackendFinding::to_canonical_value)
                    .collect(),
            ),
        ),
        ("schema_revision", integer(1)),
        (
            "supported_controls",
            supported_controls.to_canonical_value(),
        ),
    ];
    if let Some(image_digest) = image_digest {
        fields.push(("image_digest", string(image_digest.as_str())));
    }
    object(fields)
}

fn raw_digest(bytes: &[u8]) -> SecurityDigest {
    let digest = Sha256::digest(bytes);
    let mut value = String::with_capacity(71);
    value.push_str("sha256:");
    for byte in digest {
        write!(&mut value, "{byte:02x}").expect("writing to String cannot fail");
    }
    SecurityDigest::parse(value).expect("SHA-256 always produces a valid digest")
}

fn valid_opaque(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn integer(value: u64) -> CanonicalJsonValue {
    CanonicalJsonValue::Integer(
        CanonicalInteger::new(value as i64).expect("runtime security integer is I-JSON safe"),
    )
}

fn string(value: impl AsRef<str>) -> CanonicalJsonValue {
    CanonicalJsonValue::String(value.as_ref().to_owned())
}

fn object<'a>(
    fields: impl IntoIterator<Item = (&'a str, CanonicalJsonValue)>,
) -> CanonicalJsonValue {
    CanonicalJsonValue::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}
