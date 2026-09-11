//! Restricted canonical JSON values and domain-separated security digests.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

pub const EXECUTION_PLAN_DOMAIN_V1: &str = "zen-agent/execution-plan/v1";
pub const GRANT_SCOPE_DOMAIN_V1: &str = "zen-agent/grant-scope/v1";
pub const EXECUTION_REQUEST_DOMAIN_V1: &str = "zen-agent/execution-request/v1";
pub const BACKEND_ATTESTATION_DOMAIN_V1: &str = "zen-agent/backend-attestation/v1";

const MIN_SAFE_INTEGER: i64 = -9_007_199_254_740_991;
const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
const MAX_DEPTH: usize = 64;
const MAX_NODES: usize = 4096;
const MAX_OBJECT_MEMBERS: usize = 1024;
const MAX_CANONICAL_BYTES: usize = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanonicalInteger(i64);

impl CanonicalInteger {
    pub fn new(value: i64) -> Result<Self> {
        if !(MIN_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&value) {
            bail!("canonical integer is outside the I-JSON safe range");
        }
        Ok(Self(value))
    }

    pub const fn as_i64(self) -> i64 {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CanonicalJsonValue {
    Bool(bool),
    Integer(CanonicalInteger),
    String(String),
    Array(Vec<CanonicalJsonValue>),
    Object(Vec<(String, CanonicalJsonValue)>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct SecurityDigest(String);

impl SecurityDigest {
    pub fn parse(value: impl AsRef<str>) -> Result<Self> {
        let value = value.as_ref();
        let Some(hex) = value.strip_prefix("sha256:") else {
            bail!("security digest must start with lowercase sha256:");
        };
        if hex.len() != 64
            || !hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            bail!("security digest must contain exactly 64 lowercase hexadecimal characters");
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for SecurityDigest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(value).map_err(serde::de::Error::custom)
    }
}

struct CanonicalWriter {
    output: Vec<u8>,
    nodes: usize,
}

impl CanonicalWriter {
    fn new() -> Self {
        Self {
            output: Vec::new(),
            nodes: 0,
        }
    }

    fn append(&mut self, bytes: &[u8]) -> Result<()> {
        let new_len = self
            .output
            .len()
            .checked_add(bytes.len())
            .context("canonical output length overflow")?;
        if new_len > MAX_CANONICAL_BYTES {
            bail!("canonical output exceeds 65536 bytes");
        }
        self.output.extend_from_slice(bytes);
        Ok(())
    }

    fn write_value(&mut self, value: &CanonicalJsonValue, depth: usize) -> Result<()> {
        if depth > MAX_DEPTH {
            bail!("canonical value exceeds maximum depth 64");
        }
        self.nodes = self.nodes.checked_add(1).context("node count overflow")?;
        if self.nodes > MAX_NODES {
            bail!("canonical value exceeds maximum node count 4096");
        }

        match value {
            CanonicalJsonValue::Bool(true) => self.append(b"true"),
            CanonicalJsonValue::Bool(false) => self.append(b"false"),
            CanonicalJsonValue::Integer(value) => self.append(value.0.to_string().as_bytes()),
            CanonicalJsonValue::String(value) => self.write_string(value),
            CanonicalJsonValue::Array(values) => {
                self.append(b"[")?;
                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        self.append(b",")?;
                    }
                    self.write_value(value, depth + 1)?;
                }
                self.append(b"]")
            }
            CanonicalJsonValue::Object(entries) => self.write_object(entries, depth),
        }
    }

    fn write_string(&mut self, value: &str) -> Result<()> {
        if value.len() > MAX_CANONICAL_BYTES {
            bail!("canonical string exceeds output bound");
        }
        let encoded = serde_json::to_vec(value).context("failed to encode canonical string")?;
        self.append(&encoded)
    }

    fn write_object(
        &mut self,
        entries: &[(String, CanonicalJsonValue)],
        depth: usize,
    ) -> Result<()> {
        if entries.len() > MAX_OBJECT_MEMBERS {
            bail!("canonical object exceeds 1024 members");
        }

        let mut ordered = entries.iter().collect::<Vec<_>>();
        for (key, _) in &ordered {
            if key.chars().any(char::is_control) {
                bail!("canonical object key contains a control character");
            }
        }
        ordered.sort_by(|(left, _), (right, _)| left.encode_utf16().cmp(right.encode_utf16()));

        let mut seen = BTreeSet::new();
        for (key, _) in &ordered {
            if !seen.insert(key.as_str()) {
                bail!("canonical object contains a duplicate key");
            }
        }

        self.append(b"{")?;
        for (index, (key, value)) in ordered.into_iter().enumerate() {
            if index > 0 {
                self.append(b",")?;
            }
            self.write_string(key)?;
            self.append(b":")?;
            self.write_value(value, depth + 1)?;
        }
        self.append(b"}")
    }
}

pub fn canonical_bytes(value: &CanonicalJsonValue) -> Result<Vec<u8>> {
    let mut writer = CanonicalWriter::new();
    writer.write_value(value, 1)?;
    Ok(writer.output)
}

pub fn canonical_set(values: Vec<CanonicalJsonValue>) -> Result<CanonicalJsonValue> {
    let mut ordered = values
        .into_iter()
        .map(|value| canonical_bytes(&value).map(|bytes| (bytes, value)))
        .collect::<Result<Vec<_>>>()?;
    ordered.sort_by(|(left, _), (right, _)| left.cmp(right));
    if ordered
        .windows(2)
        .any(|pair| pair[0].0.as_slice() == pair[1].0.as_slice())
    {
        bail!("canonical set contains a duplicate value");
    }
    let result = CanonicalJsonValue::Array(
        ordered
            .into_iter()
            .map(|(_, value)| value)
            .collect::<Vec<_>>(),
    );
    canonical_bytes(&result)?;
    Ok(result)
}

pub fn domain_digest(domain: &str, canonical: &[u8]) -> Result<SecurityDigest> {
    if canonical.is_empty() || canonical.len() > MAX_CANONICAL_BYTES {
        bail!("canonical digest payload must contain 1..=65536 bytes");
    }

    let domain_bytes = domain.as_bytes();
    let mut hasher = Sha256::new();
    hasher.update((domain_bytes.len() as u64).to_be_bytes());
    hasher.update(domain_bytes);
    hasher.update((canonical.len() as u64).to_be_bytes());
    hasher.update(canonical);
    let digest = hasher.finalize();
    let mut encoded = String::with_capacity(71);
    encoded.push_str("sha256:");
    for byte in digest {
        write!(&mut encoded, "{byte:02x}").expect("writing to a String cannot fail");
    }
    SecurityDigest::parse(encoded)
}
