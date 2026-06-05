use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ManagedRuntimeKind {
    Node,
    Python,
}

impl ManagedRuntimeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Python => "python",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeResolutionSource {
    Disabled,
    ManualPath,
    SystemPath,
    ManagedCache,
    Unresolved,
}

impl RuntimeResolutionSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::ManualPath => "manual_path",
            Self::SystemPath => "system_path",
            Self::ManagedCache => "managed_cache",
            Self::Unresolved => "unresolved",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeResolutionState {
    Ready,
    SetupNeeded,
    DownloadDisabled,
    DownloadFailed,
    ChecksumFailed,
    ExtractFailed,
    UnsupportedPlatform,
    VersionMismatch,
    PathInvalid,
    Disabled,
}

impl RuntimeResolutionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::SetupNeeded => "setup_needed",
            Self::DownloadDisabled => "download_disabled",
            Self::DownloadFailed => "download_failed",
            Self::ChecksumFailed => "checksum_failed",
            Self::ExtractFailed => "extract_failed",
            Self::UnsupportedPlatform => "unsupported_platform",
            Self::VersionMismatch => "version_mismatch",
            Self::PathInvalid => "path_invalid",
            Self::Disabled => "disabled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ManagedRuntimeReasonCode {
    RuntimeReady,
    RuntimeDisabled,
    ManualPathInvalid,
    VersionMismatch,
    DownloadDisabled,
    DownloadFailed,
    ChecksumFailed,
    ExtractFailed,
    UnsupportedPlatform,
    SetupNeeded,
}

impl ManagedRuntimeReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RuntimeReady => "runtime.ready",
            Self::RuntimeDisabled => "runtime.disabled",
            Self::ManualPathInvalid => "runtime.manual_path_invalid",
            Self::VersionMismatch => "runtime.version_mismatch",
            Self::DownloadDisabled => "runtime.download_disabled",
            Self::DownloadFailed => "runtime.download_failed",
            Self::ChecksumFailed => "runtime.checksum_failed",
            Self::ExtractFailed => "runtime.extract_failed",
            Self::UnsupportedPlatform => "runtime.unsupported_platform",
            Self::SetupNeeded => "runtime.setup_needed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeSideEffectMode {
    None,
    Download,
}

impl RuntimeSideEffectMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Download => "download",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeVersionRequirement {
    raw: String,
}

impl RuntimeVersionRequirement {
    pub fn parse(raw: impl Into<String>) -> anyhow::Result<Self> {
        let raw = raw.into();
        if raw.trim().is_empty() {
            anyhow::bail!("runtime version requirement cannot be empty");
        }
        Ok(Self { raw })
    }

    pub fn as_str(&self) -> &str {
        &self.raw
    }

    pub fn matches_version(&self, version_output: &str) -> bool {
        let normalized = version_output
            .trim()
            .trim_start_matches("Python ")
            .trim_start_matches('v');
        let parts = normalized.split('.').collect::<Vec<_>>();
        let required = self.raw.split('.').collect::<Vec<_>>();

        match required.as_slice() {
            [major, "x"] => parts.first().is_some_and(|actual| actual == major),
            [major, minor, "x"] => {
                parts.first().is_some_and(|actual| actual == major)
                    && parts.get(1).is_some_and(|actual| actual == minor)
            }
            _ => normalized == self.raw,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedRuntimeKindConfig {
    pub enabled: bool,
    pub required_version: RuntimeVersionRequirement,
    pub manual_path: Option<String>,
    pub download_source: Option<String>,
    pub checksum: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedRuntimeConfig {
    pub prefer_system: bool,
    pub auto_download_fallback: bool,
    pub cache_dir: Option<String>,
    pub node: ManagedRuntimeKindConfig,
    pub python: ManagedRuntimeKindConfig,
}

impl Default for ManagedRuntimeConfig {
    fn default() -> Self {
        Self {
            prefer_system: true,
            auto_download_fallback: false,
            cache_dir: None,
            node: ManagedRuntimeKindConfig {
                enabled: true,
                required_version: RuntimeVersionRequirement::parse("22.x")
                    .expect("valid default node requirement"),
                manual_path: None,
                download_source: None,
                checksum: None,
            },
            python: ManagedRuntimeKindConfig {
                enabled: true,
                required_version: RuntimeVersionRequirement::parse("3.12.x")
                    .expect("valid default python requirement"),
                manual_path: None,
                download_source: None,
                checksum: None,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeResolutionEvidence {
    pub runtime_kind: ManagedRuntimeKind,
    pub required_version: String,
    pub resolved_version: Option<String>,
    pub source: RuntimeResolutionSource,
    pub state: RuntimeResolutionState,
    pub path_label: Option<String>,
    pub cache_key: Option<String>,
    pub checksum_state: Option<String>,
    pub download_source_label: Option<String>,
    pub reason_code: ManagedRuntimeReasonCode,
    pub operator_hint: Option<String>,
    pub side_effects: RuntimeSideEffectMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeBootstrapEvidence {
    pub runtime_kind: ManagedRuntimeKind,
    pub required_version: String,
    pub resolved_version: Option<String>,
    pub state: RuntimeResolutionState,
    pub source: RuntimeResolutionSource,
    pub cache_key: Option<String>,
    pub checksum_state: Option<String>,
    pub download_source_label: Option<String>,
    pub path_label: Option<String>,
    pub reason_code: ManagedRuntimeReasonCode,
    pub operator_hint: Option<String>,
    pub side_effects: RuntimeSideEffectMode,
}
