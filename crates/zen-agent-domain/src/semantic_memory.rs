use crate::{MemoryId, MemoryRecord};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EmbeddingIdentity {
    pub model_id: String,
    pub model_revision: String,
    pub weights_sha256: String,
    pub tokenizer_sha256: String,
    pub dimensions: u16,
    pub preprocessing_revision: u16,
    pub chunk_revision: u16,
    pub pooling_revision: u16,
    pub runtime_revision: String,
}
impl EmbeddingIdentity {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.model_id.is_empty()
                && self.model_id.len() <= 256
                && !self.model_id.chars().any(char::is_control),
            "semantic.identity_invalid"
        );
        ensure!(
            is_lower_hex(&self.model_revision, 40)
                && is_lower_hex(&self.weights_sha256, 64)
                && is_lower_hex(&self.tokenizer_sha256, 64),
            "semantic.identity_invalid"
        );
        ensure!(
            self.dimensions == 384
                && self.preprocessing_revision > 0
                && self.chunk_revision > 0
                && self.pooling_revision > 0,
            "semantic.identity_invalid"
        );
        ensure!(
            !self.runtime_revision.is_empty()
                && self.runtime_revision.len() <= 128
                && !self.runtime_revision.chars().any(char::is_control),
            "semantic.identity_invalid"
        );
        Ok(())
    }
    pub fn fingerprint(&self) -> String {
        let mut hash = Sha256::new();
        hash.update(b"zen-agent/embedding-identity/v1\0");
        for value in [
            &self.model_id,
            &self.model_revision,
            &self.weights_sha256,
            &self.tokenizer_sha256,
            &self.runtime_revision,
        ] {
            hash.update((value.len() as u64).to_le_bytes());
            hash.update(value.as_bytes());
        }
        for value in [
            self.dimensions,
            self.preprocessing_revision,
            self.chunk_revision,
            self.pooling_revision,
        ] {
            hash.update(value.to_le_bytes());
        }
        format!("{:x}", hash.finalize())
    }
}
pub fn is_lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
#[derive(Deserialize)]
#[serde(remote = "EmbeddingIdentity", deny_unknown_fields)]
struct IdentityFields {
    model_id: String,
    model_revision: String,
    weights_sha256: String,
    tokenizer_sha256: String,
    dimensions: u16,
    preprocessing_revision: u16,
    chunk_revision: u16,
    pooling_revision: u16,
    runtime_revision: String,
}
impl<'de> Deserialize<'de> for EmbeddingIdentity {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> std::result::Result<Self, D::Error> {
        let value = IdentityFields::deserialize(de)?;
        value.validate().map_err(serde::de::Error::custom)?;
        Ok(value)
    }
}
pub fn validate_vector(vector: &[f32], dimensions: u16) -> Result<()> {
    ensure!(
        dimensions == 384 && vector.len() == usize::from(dimensions),
        "semantic.vector_dimension_invalid"
    );
    ensure!(
        vector.iter().all(|v| v.is_finite()),
        "semantic.vector_nonfinite"
    );
    let norm = vector
        .iter()
        .map(|v| f64::from(*v).powi(2))
        .sum::<f64>()
        .sqrt();
    ensure!((norm - 1.).abs() <= 1e-3, "semantic.vector_norm_invalid");
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct SemanticPartition {
    pub key: String,
}
impl SemanticPartition {
    pub fn parse(key: &str) -> Result<Self> {
        if let Some(rest) = key.strip_prefix("OWNER:") {
            let (owner, local) = rest
                .split_once(':')
                .ok_or_else(|| anyhow::anyhow!("semantic.partition_invalid"))?;
            let id = uuid::Uuid::parse_str(owner)?;
            ensure!(
                !id.is_nil() && !local.starts_with("OWNER:"),
                "semantic.partition_invalid"
            );
            Self::parse(local)?;
            return Ok(Self { key: key.into() });
        }
        let valid = key == "USER"
            || key.strip_prefix("WORKSPACE:").is_some_and(|id| {
                !id.trim().is_empty()
                    && id == id.trim()
                    && id.len() <= 1024
                    && !id.chars().any(char::is_control)
            });
        ensure!(valid, "semantic.partition_invalid");
        Ok(Self { key: key.into() })
    }
    pub fn for_owner(owner: &crate::UserId, local: Self) -> Result<Self> {
        if *owner == crate::UserId::local_single_user() {
            return Ok(local);
        }
        Self::parse(&format!("OWNER:{}:{}", owner.0, local.key))
    }
    pub fn workspace(id: &str) -> Result<Self> {
        Self::parse(&format!("WORKSPACE:{id}"))
    }
    pub fn validate(&self) -> Result<()> {
        Self::parse(&self.key).map(|_| ())
    }
}
impl<'de> Deserialize<'de> for SemanticPartition {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fields {
            key: String,
        }
        Self::parse(&Fields::deserialize(de)?.key).map_err(serde::de::Error::custom)
    }
}
/// Internal tokenizer output. Byte ranges refer to the unprefixed source body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddingChunk {
    pub text: String,
    pub start_byte: u32,
    pub end_byte: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbeddingPurpose {
    Query,
    Passage,
}
#[derive(Debug, Clone)]
pub struct EmbeddingRequest {
    pub purpose: EmbeddingPurpose,
    pub texts: Vec<String>,
}
#[derive(Debug, Clone)]
pub struct EmbeddingBatch {
    pub identity: EmbeddingIdentity,
    pub vectors: Vec<Vec<f32>>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticBuild {
    pub generation: String,
    pub partition: SemanticPartition,
    pub identity: EmbeddingIdentity,
    pub source_watermark: u64,
    pub desired_nonce: u64,
}
#[derive(Debug, Clone)]
pub struct SemanticSource {
    pub memory: MemoryRecord,
    pub source_revision: u64,
    pub source_digest: String,
}
#[derive(Debug, Clone)]
pub struct SemanticSourcePage {
    pub rows: Vec<SemanticSource>,
    pub next_cursor: Option<String>,
    pub complete: bool,
}
#[derive(Debug, Clone)]
pub struct SemanticVectorRow {
    pub memory_id: MemoryId,
    pub chunk_no: u16,
    pub source_revision: u64,
    pub source_digest: String,
    pub start_byte: u32,
    pub end_byte: u32,
    pub vector: Vec<f32>,
}
#[derive(Debug, Clone)]
pub struct SemanticPrivacyExclusion {
    pub memory_id: MemoryId,
    pub source_revision: u64,
    pub source_digest: String,
}
#[derive(Debug, Clone)]
pub struct SemanticActive {
    pub build: SemanticBuild,
    pub vector_count: u32,
    pub privacy_excluded_count: u32,
    pub complete: bool,
    pub source_watermark: u64,
    pub lease_id: Option<String>,
}
#[derive(Debug, Clone)]
pub struct SemanticVectorPage {
    pub rows: Vec<SemanticVectorRow>,
    pub next_cursor: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SemanticPublish {
    Activated,
    SourceChanged,
    GenerationConflict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticCalibration {
    pub identity_digest: String,
    pub revision: u16,
    pub knots: Vec<(u32, u16)>,
}
impl SemanticCalibration {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            is_lower_hex(&self.identity_digest, 64) && self.revision == 3,
            "semantic.calibration_invalid"
        );
        ensure!(
            (2..=64).contains(&self.knots.len())
                && self.knots.first().map(|k| k.0) == Some(0)
                && self.knots.last().map(|k| k.0) == Some(1_000_000),
            "semantic.calibration_invalid"
        );
        ensure!(
            self.knots.iter().all(|k| k.1 <= 1000)
                && self
                    .knots
                    .windows(2)
                    .all(|k| k[0].0 < k[1].0 && k[0].1 <= k[1].1),
            "semantic.calibration_invalid"
        );
        Ok(())
    }
    pub fn digest(&self) -> Result<String> {
        self.validate()?;
        let mut hash = Sha256::new();
        hash.update(b"zen-agent/semantic-calibration/v1\0");
        hash.update(self.identity_digest.as_bytes());
        hash.update(self.revision.to_le_bytes());
        for (x, y) in &self.knots {
            hash.update(x.to_le_bytes());
            hash.update(y.to_le_bytes());
        }
        Ok(format!("{:x}", hash.finalize()))
    }
    pub fn normalize(&self, raw: u32) -> Result<u16> {
        self.validate()?;
        ensure!(raw <= 1_000_000, "semantic.score_invalid");
        let pair = self.knots.windows(2).find(|pair| raw <= pair[1].0).unwrap();
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        Ok(y0
            + ((u64::from(raw - x0) * u64::from(y1 - y0) + u64::from(x1 - x0) / 2)
                / u64::from(x1 - x0)) as u16)
    }
}
