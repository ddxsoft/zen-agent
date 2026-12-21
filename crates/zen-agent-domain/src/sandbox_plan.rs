//! Immutable v0.20.0 sandbox execution-plan contracts.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

use crate::{
    canonical_bytes, canonical_set, domain_digest, ApprovalMode, ApprovalScope, BackendKind,
    CanonicalInteger, CanonicalJsonValue, ExecutionMode, ExecutionOrigin, ProcessOperationKind,
    RiskAssessment, RiskClass, SecurityDigest, EXECUTION_PLAN_DOMAIN_V1,
    EXECUTION_REQUEST_DOMAIN_V1,
};

pub const MAX_PROCESS_SESSION_TTL_SECONDS: u64 = 28_800;
pub const SHELL_DEFAULT_TIMEOUT_SECS: u64 = 120;
pub const SHELL_MAX_TIMEOUT_SECS: u64 = 600;
/// Default bounded wait for `native.shell.cancel` (tool and workbench) when
/// `wait_secs` is omitted.
pub const DEFAULT_SHELL_CANCEL_WAIT_SECS: u64 = 5;
/// Hard ceiling for one `native.shell.cancel` bounded wait (tool and workbench).
pub const MAX_SHELL_CANCEL_WAIT_SECS: u64 = 10;
const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxControl {
    ReadOnlyRoot,
    FilesystemPolicy,
    NetworkIsolation,
    EnvironmentAllowlist,
    SuspendedStart,
    ProcessTreeContainment,
    CpuLimit,
    MemoryLimit,
    PidsLimit,
    DiskLimit,
    WritableLayerLimit,
    ScratchLimit,
    WallClockLimit,
    InputLimit,
    OutputLimit,
    ResourceIdentity,
    NoNewPrivileges,
    RestrictedIdentity,
    RunAsNonRoot,
}

impl SandboxControl {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnlyRoot => "read_only_root",
            Self::FilesystemPolicy => "filesystem_policy",
            Self::NetworkIsolation => "network_isolation",
            Self::EnvironmentAllowlist => "environment_allowlist",
            Self::SuspendedStart => "suspended_start",
            Self::ProcessTreeContainment => "process_tree_containment",
            Self::CpuLimit => "cpu_limit",
            Self::MemoryLimit => "memory_limit",
            Self::PidsLimit => "pids_limit",
            Self::DiskLimit => "disk_limit",
            Self::WritableLayerLimit => "writable_layer_limit",
            Self::ScratchLimit => "scratch_limit",
            Self::WallClockLimit => "wall_clock_limit",
            Self::InputLimit => "input_limit",
            Self::OutputLimit => "output_limit",
            Self::ResourceIdentity => "resource_identity",
            Self::NoNewPrivileges => "no_new_privileges",
            Self::RestrictedIdentity => "restricted_identity",
            Self::RunAsNonRoot => "run_as_non_root",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExecutionIdentity(Uuid);

impl ExecutionIdentity {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }

    pub fn parse(value: &str) -> Result<Self> {
        let parsed = Uuid::parse_str(value).context("invalid execution UUID")?;
        if parsed.hyphenated().to_string() != value {
            bail!("execution identity must be a lowercase hyphenated UUID");
        }
        Ok(Self(parsed))
    }
}

impl Default for ExecutionIdentity {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for ExecutionIdentity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0.hyphenated())
    }
}

impl Serialize for ExecutionIdentity {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for ExecutionIdentity {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilitySet {
    controls: BTreeSet<SandboxControl>,
}

impl CapabilitySet {
    pub fn new(controls: impl IntoIterator<Item = SandboxControl>) -> Self {
        Self {
            controls: controls.into_iter().collect(),
        }
    }

    pub fn contains(&self, control: SandboxControl) -> bool {
        self.controls.contains(&control)
    }

    pub fn is_superset(&self, required: &Self) -> bool {
        self.controls.is_superset(&required.controls)
    }

    pub fn iter(&self) -> impl Iterator<Item = SandboxControl> + '_ {
        self.controls.iter().copied()
    }

    pub(crate) fn to_canonical_value(&self) -> CanonicalJsonValue {
        canonical_set(
            self.controls
                .iter()
                .map(|control| CanonicalJsonValue::String(control.as_str().to_owned()))
                .collect(),
        )
        .expect("unique controls always form a canonical set")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxRequestIdentity {
    argv_digest: SecurityDigest,
    argc: u16,
    total_argv_bytes: u32,
    stdin_digest: SecurityDigest,
    stdin_bytes: u64,
    request_digest: SecurityDigest,
}

impl SandboxRequestIdentity {
    pub fn from_normalized(
        argv: &[impl AsRef<str>],
        stdin_digest: SecurityDigest,
        stdin_bytes: u64,
    ) -> Result<Self> {
        if argv.is_empty() || argv.len() > 128 {
            bail!("normalized argv must contain 1..=128 arguments");
        }
        if stdin_bytes > MIB {
            bail!("stdin exceeds 1 MiB");
        }
        let mut total = 0usize;
        let mut values = Vec::with_capacity(argv.len());
        for argument in argv {
            let argument = argument.as_ref();
            if argument.as_bytes().contains(&0) {
                bail!("normalized argv contains NUL");
            }
            total = total
                .checked_add(argument.len())
                .context("argv length overflow")?;
            values.push(CanonicalJsonValue::String(argument.to_owned()));
        }
        if total > 32 * 1024 {
            bail!("normalized argv exceeds 32 KiB");
        }
        let argv_value = CanonicalJsonValue::Array(values);
        let argv_bytes = canonical_bytes(&argv_value)?;
        let argv_digest = domain_digest(EXECUTION_REQUEST_DOMAIN_V1, &argv_bytes)?;
        let request_value = object(vec![
            ("argc", integer(argv.len() as u64)),
            ("argv_digest", string(argv_digest.as_str())),
            ("stdin_bytes", integer(stdin_bytes)),
            ("stdin_digest", string(stdin_digest.as_str())),
            ("total_argv_bytes", integer(total as u64)),
        ]);
        let request_digest = domain_digest(
            EXECUTION_REQUEST_DOMAIN_V1,
            &canonical_bytes(&request_value)?,
        )?;
        Ok(Self {
            argv_digest,
            argc: argv.len() as u16,
            total_argv_bytes: total as u32,
            stdin_digest,
            stdin_bytes,
            request_digest,
        })
    }

    pub fn argv_digest(&self) -> &SecurityDigest {
        &self.argv_digest
    }
    pub const fn argc(&self) -> u16 {
        self.argc
    }
    pub const fn total_argv_bytes(&self) -> u32 {
        self.total_argv_bytes
    }
    pub fn stdin_digest(&self) -> &SecurityDigest {
        &self.stdin_digest
    }
    pub const fn stdin_bytes(&self) -> u64 {
        self.stdin_bytes
    }
    pub fn request_digest(&self) -> &SecurityDigest {
        &self.request_digest
    }

    fn to_canonical_value(&self) -> CanonicalJsonValue {
        object(vec![
            ("argc", integer(self.argc as u64)),
            ("argv_digest", string(self.argv_digest.as_str())),
            ("request_digest", string(self.request_digest.as_str())),
            ("stdin_bytes", integer(self.stdin_bytes)),
            ("stdin_digest", string(self.stdin_digest.as_str())),
            ("total_argv_bytes", integer(self.total_argv_bytes as u64)),
        ])
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PlatformResourceIdentity {
    Windows {
        volume_serial: u32,
        file_id: String,
        reparse_tag: Option<u32>,
    },
    Linux {
        mount_id_decimal: String,
        device_major: u32,
        device_minor: u32,
        inode_decimal: String,
    },
    Snapshot {
        content_digest: SecurityDigest,
    },
    /// Identity of a private Session execution configuration, not a file or snapshot.
    SessionContainer {
        configuration_digest: SecurityDigest,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResourceIdentity {
    platform: PlatformResourceIdentity,
    content_digest: Option<SecurityDigest>,
}

impl<'de> Deserialize<'de> for ResourceIdentity {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            platform: PlatformResourceIdentity,
            content_digest: Option<SecurityDigest>,
        }

        let wire = Wire::deserialize(deserializer)?;
        let identity = Self {
            platform: wire.platform,
            content_digest: wire.content_digest,
        };
        identity.validate().map_err(serde::de::Error::custom)?;
        Ok(identity)
    }
}

impl ResourceIdentity {
    pub fn windows(
        volume_serial: u32,
        file_id: impl Into<String>,
        reparse_tag: Option<u32>,
        content_digest: Option<SecurityDigest>,
    ) -> Result<Self> {
        let file_id = file_id.into();
        if file_id.len() != 32
            || !file_id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            bail!("Windows file ID must be 32 lowercase hexadecimal characters");
        }
        if volume_serial == 0 {
            bail!("Windows volume serial must be nonzero");
        }
        Ok(Self {
            platform: PlatformResourceIdentity::Windows {
                volume_serial,
                file_id,
                reparse_tag,
            },
            content_digest,
        })
    }

    pub fn linux(
        mount_id: u64,
        device_major: u32,
        device_minor: u32,
        inode: u64,
        content_digest: Option<SecurityDigest>,
    ) -> Result<Self> {
        if mount_id == 0 || (device_major == 0 && device_minor == 0) || inode == 0 {
            bail!("Linux mount and inode must be nonzero and the device number must be valid");
        }
        Ok(Self {
            platform: PlatformResourceIdentity::Linux {
                mount_id_decimal: mount_id.to_string(),
                device_major,
                device_minor,
                inode_decimal: inode.to_string(),
            },
            content_digest,
        })
    }

    pub fn snapshot(content_digest: SecurityDigest) -> Result<Self> {
        Ok(Self {
            platform: PlatformResourceIdentity::Snapshot {
                content_digest: content_digest.clone(),
            },
            content_digest: Some(content_digest),
        })
    }

    pub fn platform(&self) -> &PlatformResourceIdentity {
        &self.platform
    }

    pub fn session_container(configuration_digest: SecurityDigest) -> Self {
        Self {
            platform: PlatformResourceIdentity::SessionContainer { configuration_digest },
            content_digest: None,
        }
    }

    pub fn content_digest(&self) -> Option<&SecurityDigest> {
        self.content_digest.as_ref()
    }

    pub(crate) fn validate(&self) -> Result<()> {
        match &self.platform {
            PlatformResourceIdentity::Windows {
                volume_serial,
                file_id,
                reparse_tag,
            } => {
                Self::windows(
                    *volume_serial,
                    file_id.clone(),
                    *reparse_tag,
                    self.content_digest.clone(),
                )?;
            }
            PlatformResourceIdentity::Linux {
                mount_id_decimal,
                device_major,
                device_minor,
                inode_decimal,
            } => {
                let mount_id = mount_id_decimal
                    .parse::<u64>()
                    .context("invalid Linux mount ID")?;
                let inode = inode_decimal
                    .parse::<u64>()
                    .context("invalid Linux inode")?;
                if mount_id.to_string() != *mount_id_decimal || inode.to_string() != *inode_decimal
                {
                    bail!("Linux decimal identities must be canonical");
                }
                Self::linux(
                    mount_id,
                    *device_major,
                    *device_minor,
                    inode,
                    self.content_digest.clone(),
                )?;
            }
            PlatformResourceIdentity::Snapshot { content_digest }
                if self.content_digest.as_ref() == Some(content_digest) => {}
            PlatformResourceIdentity::Snapshot { .. } => {
                bail!("snapshot content identity must be bound consistently")
            }
            PlatformResourceIdentity::SessionContainer { .. } if self.content_digest.is_none() => {}
            PlatformResourceIdentity::SessionContainer { .. } => {
                bail!("Session configuration identity must not claim file contents")
            }
        }
        Ok(())
    }

    fn to_canonical_value(&self) -> CanonicalJsonValue {
        let platform = match &self.platform {
            PlatformResourceIdentity::Windows {
                volume_serial,
                file_id,
                reparse_tag,
            } => {
                let mut fields = vec![
                    ("file_id", string(file_id)),
                    ("kind", string("windows")),
                    ("volume_serial", integer(*volume_serial as u64)),
                ];
                if let Some(tag) = reparse_tag {
                    fields.push(("reparse_tag", integer(*tag as u64)));
                }
                object(fields)
            }
            PlatformResourceIdentity::Linux {
                mount_id_decimal,
                device_major,
                device_minor,
                inode_decimal,
            } => object(vec![
                ("device_major", integer(*device_major as u64)),
                ("device_minor", integer(*device_minor as u64)),
                ("inode", string(inode_decimal)),
                ("kind", string("linux")),
                ("mount_id", string(mount_id_decimal)),
            ]),
            PlatformResourceIdentity::Snapshot { content_digest } => object(vec![
                ("content_digest", string(content_digest.as_str())),
                ("kind", string("snapshot")),
            ]),
            PlatformResourceIdentity::SessionContainer { configuration_digest } => object(vec![
                ("configuration_digest", string(configuration_digest.as_str())),
                ("kind", string("session_container")),
            ]),
        };
        let mut fields = vec![("platform", platform)];
        if let Some(content_digest) = &self.content_digest {
            if !matches!(self.platform, PlatformResourceIdentity::Snapshot { .. }) {
                fields.push(("content_digest", string(content_digest.as_str())));
            }
        }
        object(fields)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResourceBinding {
    display_path: String,
    resource_identity: ResourceIdentity,
}

impl<'de> Deserialize<'de> for ResourceBinding {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            display_path: String,
            resource_identity: ResourceIdentity,
        }

        let wire = Wire::deserialize(deserializer)?;
        Self::new(wire.display_path, wire.resource_identity).map_err(serde::de::Error::custom)
    }
}

impl ResourceBinding {
    pub fn new(
        display_path: impl Into<String>,
        resource_identity: ResourceIdentity,
    ) -> Result<Self> {
        let display_path = display_path.into();
        validate_text("display path", &display_path, 1024)?;
        if !is_absolute_path(&display_path) || !is_normalized_path(&display_path) {
            bail!("display path must be absolute and normalized without dot segments");
        }
        resource_identity.validate()?;
        Ok(Self {
            display_path,
            resource_identity,
        })
    }

    pub fn display_path(&self) -> &str {
        &self.display_path
    }

    pub fn resource_identity(&self) -> &ResourceIdentity {
        &self.resource_identity
    }

    pub(crate) fn validate(&self) -> Result<()> {
        Self::new(self.display_path.clone(), self.resource_identity.clone()).map(|_| ())
    }

    pub fn to_canonical_value(&self) -> CanonicalJsonValue {
        object(vec![
            ("display_path", string(&self.display_path)),
            (
                "resource_identity",
                self.resource_identity.to_canonical_value(),
            ),
        ])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MountAccess {
    ReadOnly,
    ReadWrite,
}

impl MountAccess {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::ReadWrite => "read_write",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MountRule {
    source: ResourceBinding,
    target: String,
    access: MountAccess,
    max_bytes: Option<u64>,
    max_files: Option<u32>,
}

impl MountRule {
    pub fn new(
        source: ResourceBinding,
        target: impl Into<String>,
        access: MountAccess,
        max_bytes: Option<u64>,
        max_files: Option<u32>,
    ) -> Result<Self> {
        let target = target.into();
        validate_text("mount target", &target, 1024)?;
        if !is_absolute_path(&target) || !is_normalized_path(&target) {
            bail!("mount target must be absolute and normalized without dot segments");
        }
        match access {
            MountAccess::ReadOnly if max_bytes.is_some() || max_files.is_some() => {
                bail!("read-only mounts must not carry write quotas")
            }
            MountAccess::ReadWrite
                if max_bytes == Some(0)
                    || max_files == Some(0)
                    || max_bytes.is_none()
                    || max_files.is_none() =>
            {
                bail!("read-write mounts require nonzero byte and file quotas")
            }
            _ => {}
        }
        Ok(Self {
            source,
            target,
            access,
            max_bytes,
            max_files,
        })
    }

    pub fn source(&self) -> &ResourceBinding {
        &self.source
    }
    pub fn target(&self) -> &str {
        &self.target
    }
    pub const fn access(&self) -> MountAccess {
        self.access
    }
    pub const fn max_bytes(&self) -> Option<u64> {
        self.max_bytes
    }
    pub const fn max_files(&self) -> Option<u32> {
        self.max_files
    }

    pub fn is_within(&self, ceiling: &Self) -> bool {
        self.source == ceiling.source
            && self.target == ceiling.target
            && self.access <= ceiling.access
            && optional_limit_within(self.max_bytes, ceiling.max_bytes)
            && optional_limit_within(
                self.max_files.map(u64::from),
                ceiling.max_files.map(u64::from),
            )
    }

    pub(crate) fn to_canonical_value(&self) -> CanonicalJsonValue {
        let mut fields = vec![
            ("access", string(self.access.as_str())),
            ("source", self.source.to_canonical_value()),
            ("target", string(&self.target)),
        ];
        if let Some(value) = self.max_bytes {
            fields.push(("max_bytes", integer(value)));
        }
        if let Some(value) = self.max_files {
            fields.push(("max_files", integer(value as u64)));
        }
        object(fields)
    }
}

impl<'de> Deserialize<'de> for MountRule {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            source: ResourceBinding,
            target: String,
            access: MountAccess,
            max_bytes: Option<u64>,
            max_files: Option<u32>,
        }

        let wire = Wire::deserialize(deserializer)?;
        Self::new(
            wire.source,
            wire.target,
            wire.access,
            wire.max_bytes,
            wire.max_files,
        )
        .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkMode {
    None,
}

impl NetworkMode {
    pub(crate) const fn as_str(self) -> &'static str {
        "none"
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EnvironmentPolicy {
    variable_names: BTreeSet<String>,
    secret_references: BTreeSet<String>,
}

impl<'de> Deserialize<'de> for EnvironmentPolicy {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            variable_names: BTreeSet<String>,
            secret_references: BTreeSet<String>,
        }

        let wire = Wire::deserialize(deserializer)?;
        Self::new(wire.variable_names, wire.secret_references).map_err(serde::de::Error::custom)
    }
}

impl EnvironmentPolicy {
    pub fn empty() -> Self {
        Self {
            variable_names: BTreeSet::new(),
            secret_references: BTreeSet::new(),
        }
    }

    pub fn new(
        variable_names: impl IntoIterator<Item = String>,
        secret_references: impl IntoIterator<Item = String>,
    ) -> Result<Self> {
        let variable_names = variable_names.into_iter().collect::<BTreeSet<_>>();
        let secret_references = secret_references.into_iter().collect::<BTreeSet<_>>();
        for name in variable_names.iter().chain(&secret_references) {
            if !valid_environment_name(name) {
                bail!("environment names must match ^[A-Z_][A-Z0-9_]{{0,127}}$");
            }
        }
        Ok(Self {
            variable_names,
            secret_references,
        })
    }

    pub fn is_subset_of(&self, ceiling: &Self) -> bool {
        self.variable_names.is_subset(&ceiling.variable_names)
            && self.secret_references.is_subset(&ceiling.secret_references)
    }

    pub fn variable_names(&self) -> &BTreeSet<String> {
        &self.variable_names
    }
    pub fn secret_references(&self) -> &BTreeSet<String> {
        &self.secret_references
    }

    pub(crate) fn to_canonical_value(&self) -> CanonicalJsonValue {
        object(vec![
            (
                "secret_references",
                canonical_strings(self.secret_references.iter()),
            ),
            (
                "variable_names",
                canonical_strings(self.variable_names.iter()),
            ),
        ])
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResourceLimits {
    cpu_millis: u32,
    memory_bytes: u64,
    pids: u32,
    tmpfs_bytes: u64,
    writable_layer_bytes: u64,
    scratch_bytes: u64,
    output_root_bytes: u64,
    wall_clock_ms: u64,
    max_input_bytes: u64,
    max_output_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_file_size_bytes: Option<u64>,
}

impl<'de> Deserialize<'de> for ResourceLimits {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            cpu_millis: u32,
            memory_bytes: u64,
            pids: u32,
            tmpfs_bytes: u64,
            writable_layer_bytes: u64,
            scratch_bytes: u64,
            output_root_bytes: u64,
            wall_clock_ms: u64,
            max_input_bytes: u64,
            max_output_bytes: u64,
            #[serde(default)]
            max_file_size_bytes: Option<u64>,
        }

        let wire = Wire::deserialize(deserializer)?;
        let limits = Self::new(
            wire.cpu_millis,
            wire.memory_bytes,
            wire.pids,
            wire.tmpfs_bytes,
            wire.writable_layer_bytes,
            wire.scratch_bytes,
            wire.output_root_bytes,
            wire.wall_clock_ms,
            wire.max_input_bytes,
            wire.max_output_bytes,
        )
        .map_err(serde::de::Error::custom)?;
        match wire.max_file_size_bytes {
            Some(bytes) => limits
                .with_max_file_size_bytes(bytes)
                .map_err(serde::de::Error::custom),
            None => Ok(limits),
        }
    }
}

impl ResourceLimits {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cpu_millis: u32,
        memory_bytes: u64,
        pids: u32,
        tmpfs_bytes: u64,
        writable_layer_bytes: u64,
        scratch_bytes: u64,
        output_root_bytes: u64,
        wall_clock_ms: u64,
        max_input_bytes: u64,
        max_output_bytes: u64,
    ) -> Result<Self> {
        if !(1..=64_000).contains(&cpu_millis)
            || !(16 * MIB..=64 * GIB).contains(&memory_bytes)
            || !(1..=4096).contains(&pids)
            || !(MIB..=16 * GIB).contains(&tmpfs_bytes)
            || !(MIB..=16 * GIB).contains(&writable_layer_bytes)
            || !(MIB..=16 * GIB).contains(&scratch_bytes)
            || !(MIB..=16 * GIB).contains(&output_root_bytes)
            || !(1..=86_400_000).contains(&wall_clock_ms)
            || !(1..=MIB).contains(&max_input_bytes)
            || !(1..=16 * MIB).contains(&max_output_bytes)
        {
            bail!("sandbox resource limit is zero, unbounded, or outside its hard ceiling");
        }
        Ok(Self {
            cpu_millis,
            memory_bytes,
            pids,
            tmpfs_bytes,
            writable_layer_bytes,
            scratch_bytes,
            output_root_bytes,
            wall_clock_ms,
            max_input_bytes,
            max_output_bytes,
            max_file_size_bytes: None,
        })
    }

    pub fn with_max_file_size_bytes(mut self, bytes: u64) -> Result<Self> {
        if bytes < self.max_output_bytes || bytes > 2 * GIB {
            bail!("max_file_size_bytes must be within max_output_bytes..=2GiB");
        }
        self.max_file_size_bytes = Some(bytes);
        Ok(self)
    }

    pub fn with_output_limit(mut self, max_output_bytes: u64) -> Result<Self> {
        if !(1..=16 * MIB).contains(&max_output_bytes)
            || self
                .max_file_size_bytes
                .is_some_and(|file_size| file_size < max_output_bytes)
        {
            bail!("max_output_bytes is zero, unbounded, or outside its hard ceiling");
        }
        self.max_output_bytes = max_output_bytes;
        Ok(self)
    }

    pub fn with_timeout_seconds(mut self, timeout_seconds: u64) -> Result<Self> {
        if !(1..=SHELL_MAX_TIMEOUT_SECS).contains(&timeout_seconds) {
            bail!("timeout_seconds must be within 1..={SHELL_MAX_TIMEOUT_SECS} seconds");
        }
        self.wall_clock_ms = timeout_seconds * 1_000;
        Ok(self)
    }

    pub fn bounded_defaults() -> Self {
        Self::new(
            1000,
            512 * MIB,
            32,
            64 * MIB,
            64 * MIB,
            512 * MIB,
            64 * MIB,
            120_000,
            MIB,
            65_536,
        )
        .expect("bounded defaults satisfy hard ceilings")
    }

    pub fn is_within(&self, ceiling: &Self) -> bool {
        self.cpu_millis <= ceiling.cpu_millis
            && self.memory_bytes <= ceiling.memory_bytes
            && self.pids <= ceiling.pids
            && self.tmpfs_bytes <= ceiling.tmpfs_bytes
            && self.writable_layer_bytes <= ceiling.writable_layer_bytes
            && self.scratch_bytes <= ceiling.scratch_bytes
            && self.output_root_bytes <= ceiling.output_root_bytes
            && self.wall_clock_ms <= ceiling.wall_clock_ms
            && self.max_input_bytes <= ceiling.max_input_bytes
            && self.max_output_bytes <= ceiling.max_output_bytes
            && optional_limit_within(self.max_file_size_bytes, ceiling.max_file_size_bytes)
    }

    pub const fn max_file_size_bytes(&self) -> Option<u64> {
        self.max_file_size_bytes
    }

    pub const fn max_input_bytes(&self) -> u64 {
        self.max_input_bytes
    }
    pub const fn max_output_bytes(&self) -> u64 {
        self.max_output_bytes
    }
    pub const fn cpu_millis(&self) -> u32 {
        self.cpu_millis
    }
    pub const fn memory_bytes(&self) -> u64 {
        self.memory_bytes
    }
    pub const fn pids(&self) -> u32 {
        self.pids
    }
    pub const fn tmpfs_bytes(&self) -> u64 {
        self.tmpfs_bytes
    }
    pub const fn writable_layer_bytes(&self) -> u64 {
        self.writable_layer_bytes
    }
    pub const fn scratch_bytes(&self) -> u64 {
        self.scratch_bytes
    }
    pub const fn output_root_bytes(&self) -> u64 {
        self.output_root_bytes
    }
    pub const fn wall_clock_ms(&self) -> u64 {
        self.wall_clock_ms
    }

    pub(crate) fn to_canonical_value(&self) -> CanonicalJsonValue {
        let mut fields = vec![
            ("cpu_millis", integer(self.cpu_millis as u64)),
            ("max_input_bytes", integer(self.max_input_bytes)),
            ("max_output_bytes", integer(self.max_output_bytes)),
            ("memory_bytes", integer(self.memory_bytes)),
            ("output_root_bytes", integer(self.output_root_bytes)),
            ("pids", integer(self.pids as u64)),
            ("scratch_bytes", integer(self.scratch_bytes)),
            ("tmpfs_bytes", integer(self.tmpfs_bytes)),
            ("wall_clock_ms", integer(self.wall_clock_ms)),
            ("writable_layer_bytes", integer(self.writable_layer_bytes)),
        ];
        if let Some(max_file_size_bytes) = self.max_file_size_bytes {
            fields.push(("max_file_size_bytes", integer(max_file_size_bytes)));
        }
        object(fields)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessPolicy {
    pub operation: ProcessOperationKind,
    pub mode: ExecutionMode,
    pub allow_children: bool,
    pub kill_process_tree: bool,
}

impl ProcessPolicy {
    fn to_canonical_value(&self) -> CanonicalJsonValue {
        object(vec![
            (
                "allow_children",
                CanonicalJsonValue::Bool(self.allow_children),
            ),
            (
                "kill_process_tree",
                CanonicalJsonValue::Bool(self.kill_process_tree),
            ),
            ("mode", string(self.mode.as_str())),
            ("operation", string(self.operation.as_str())),
        ])
    }
}

#[derive(Debug, Clone)]
pub struct SandboxExecutionPlanInput {
    pub execution_id: ExecutionIdentity,
    pub schema_revision: u16,
    pub policy_revision: String,
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub origin: ExecutionOrigin,
    pub tool_name: String,
    pub tool_descriptor_digest: SecurityDigest,
    pub backend: BackendKind,
    pub backend_version: String,
    pub backend_attestation_digest: SecurityDigest,
    pub authorization_root: ResourceBinding,
    pub working_directory: ResourceBinding,
    pub executable: ResourceBinding,
    pub inputs: Vec<ResourceBinding>,
    pub request_identity: SandboxRequestIdentity,
    pub mounts: Vec<MountRule>,
    pub network: NetworkMode,
    pub environment: EnvironmentPolicy,
    pub environment_values: BTreeMap<String, String>,
    pub resources: ResourceLimits,
    pub process: ProcessPolicy,
    pub process_session_ttl_seconds: Option<u64>,
    pub normalized_action_digest: SecurityDigest,
    pub risk: RiskAssessment,
    pub approval_mode: ApprovalMode,
    pub legal_approval_scopes: BTreeSet<ApprovalScope>,
    pub required_controls: CapabilitySet,
}

#[derive(Debug, Clone)]
pub struct SandboxExecutionPlan {
    input: SandboxExecutionPlanInput,
    execution_plan_digest: SecurityDigest,
}

impl SandboxExecutionPlan {
    pub fn new(input: SandboxExecutionPlanInput) -> Result<Self> {
        validate_plan(&input)?;
        let canonical = plan_canonical_value(&input);
        let execution_plan_digest =
            domain_digest(EXECUTION_PLAN_DOMAIN_V1, &canonical_bytes(&canonical)?)?;
        Ok(Self {
            input,
            execution_plan_digest,
        })
    }

    pub fn execution_id(&self) -> &ExecutionIdentity {
        &self.input.execution_id
    }
    pub const fn schema_revision(&self) -> u16 {
        self.input.schema_revision
    }
    pub fn policy_revision(&self) -> &str {
        &self.input.policy_revision
    }
    pub fn workspace_id(&self) -> &str {
        &self.input.workspace_id
    }
    pub fn session_id(&self) -> &str {
        &self.input.session_id
    }
    pub fn task_id(&self) -> &str {
        &self.input.task_id
    }
    pub const fn origin(&self) -> ExecutionOrigin {
        self.input.origin
    }
    pub fn tool_name(&self) -> &str {
        &self.input.tool_name
    }
    pub fn tool_descriptor_digest(&self) -> &SecurityDigest {
        &self.input.tool_descriptor_digest
    }
    pub fn request_identity(&self) -> &SandboxRequestIdentity {
        &self.input.request_identity
    }
    pub fn execution_plan_digest(&self) -> &SecurityDigest {
        &self.execution_plan_digest
    }
    pub fn backend(&self) -> BackendKind {
        self.input.backend
    }
    pub fn backend_version(&self) -> &str {
        &self.input.backend_version
    }
    pub fn backend_attestation_digest(&self) -> &SecurityDigest {
        &self.input.backend_attestation_digest
    }
    pub fn required_controls(&self) -> &CapabilitySet {
        &self.input.required_controls
    }
    pub fn resources(&self) -> &ResourceLimits {
        &self.input.resources
    }
    pub const fn network(&self) -> NetworkMode {
        self.input.network
    }
    pub fn environment(&self) -> &EnvironmentPolicy {
        &self.input.environment
    }
    pub fn environment_values(&self) -> &BTreeMap<String, String> {
        &self.input.environment_values
    }
    pub fn process(&self) -> &ProcessPolicy {
        &self.input.process
    }
    pub const fn process_session_ttl_seconds(&self) -> Option<u64> {
        self.input.process_session_ttl_seconds
    }
    pub fn authorization_root(&self) -> &ResourceBinding {
        &self.input.authorization_root
    }
    pub fn working_directory(&self) -> &ResourceBinding {
        &self.input.working_directory
    }
    pub fn executable(&self) -> &ResourceBinding {
        &self.input.executable
    }
    pub fn inputs(&self) -> &[ResourceBinding] {
        &self.input.inputs
    }
    pub fn mounts(&self) -> &[MountRule] {
        &self.input.mounts
    }
    pub fn normalized_action_digest(&self) -> &SecurityDigest {
        &self.input.normalized_action_digest
    }
    pub fn risk(&self) -> &RiskAssessment {
        &self.input.risk
    }
    pub const fn approval_mode(&self) -> ApprovalMode {
        self.input.approval_mode
    }
    pub fn legal_approval_scopes(&self) -> &BTreeSet<ApprovalScope> {
        &self.input.legal_approval_scopes
    }
    pub fn to_canonical_value(&self) -> CanonicalJsonValue {
        plan_canonical_value(&self.input)
    }

    pub fn to_persistence_json(&self) -> Result<String> {
        let input = &self.input;
        let wire = SandboxExecutionPlanPersistenceWireV1 {
            persistence_schema_revision: 1,
            execution_id: input.execution_id.clone(),
            schema_revision: input.schema_revision,
            policy_revision: input.policy_revision.clone(),
            workspace_id: input.workspace_id.clone(),
            session_id: input.session_id.clone(),
            task_id: input.task_id.clone(),
            origin: input.origin,
            tool_name: input.tool_name.clone(),
            tool_descriptor_digest: input.tool_descriptor_digest.clone(),
            backend: input.backend,
            backend_version: input.backend_version.clone(),
            backend_attestation_digest: input.backend_attestation_digest.clone(),
            authorization_root: input.authorization_root.clone(),
            working_directory: input.working_directory.clone(),
            executable: input.executable.clone(),
            inputs: input.inputs.clone(),
            request_identity: SandboxRequestIdentityWireV1 {
                argv_digest: input.request_identity.argv_digest.clone(),
                argc: input.request_identity.argc,
                total_argv_bytes: input.request_identity.total_argv_bytes,
                stdin_digest: input.request_identity.stdin_digest.clone(),
                stdin_bytes: input.request_identity.stdin_bytes,
                request_digest: input.request_identity.request_digest.clone(),
            },
            mounts: input.mounts.clone(),
            network: input.network,
            environment: input.environment.clone(),
            environment_values: input.environment_values.clone(),
            resources: input.resources.clone(),
            process: input.process.clone(),
            process_session_ttl_seconds: input.process_session_ttl_seconds,
            normalized_action_digest: input.normalized_action_digest.clone(),
            risk: input.risk.clone(),
            approval_mode: input.approval_mode,
            legal_approval_scopes: input.legal_approval_scopes.clone(),
            required_controls: input.required_controls.clone(),
            execution_plan_digest: self.execution_plan_digest.clone(),
        };
        Ok(serde_json::to_string(&wire)?)
    }

    pub fn from_persistence_json(json: &str) -> Result<Self> {
        if json.len() > 256 * 1024 {
            bail!("sandbox execution plan persistence JSON exceeds 256 KiB");
        }
        let wire: SandboxExecutionPlanPersistenceWireV1 = serde_json::from_str(json)?;
        if wire.persistence_schema_revision != 1 {
            bail!("sandbox execution plan persistence schema revision must be 1");
        }
        if wire.request_identity.argc == 0
            || wire.request_identity.argc > 128
            || wire.request_identity.total_argv_bytes > 32 * 1024
            || wire.request_identity.stdin_bytes > MIB
        {
            bail!("sandbox request identity bounds exceeded");
        }
        let request_value = object(vec![
            ("argc", integer(wire.request_identity.argc as u64)),
            (
                "argv_digest",
                string(wire.request_identity.argv_digest.as_str()),
            ),
            ("stdin_bytes", integer(wire.request_identity.stdin_bytes)),
            (
                "stdin_digest",
                string(wire.request_identity.stdin_digest.as_str()),
            ),
            (
                "total_argv_bytes",
                integer(wire.request_identity.total_argv_bytes as u64),
            ),
        ]);
        let recomputed_request_digest = domain_digest(
            EXECUTION_REQUEST_DOMAIN_V1,
            &canonical_bytes(&request_value)?,
        )?;
        if recomputed_request_digest != wire.request_identity.request_digest {
            bail!("persisted sandbox request identity digest mismatch");
        }
        let plan = Self::new(SandboxExecutionPlanInput {
            execution_id: wire.execution_id,
            schema_revision: wire.schema_revision,
            policy_revision: wire.policy_revision,
            workspace_id: wire.workspace_id,
            session_id: wire.session_id,
            task_id: wire.task_id,
            origin: wire.origin,
            tool_name: wire.tool_name,
            tool_descriptor_digest: wire.tool_descriptor_digest,
            backend: wire.backend,
            backend_version: wire.backend_version,
            backend_attestation_digest: wire.backend_attestation_digest,
            authorization_root: wire.authorization_root,
            working_directory: wire.working_directory,
            executable: wire.executable,
            inputs: wire.inputs,
            request_identity: SandboxRequestIdentity {
                argv_digest: wire.request_identity.argv_digest,
                argc: wire.request_identity.argc,
                total_argv_bytes: wire.request_identity.total_argv_bytes,
                stdin_digest: wire.request_identity.stdin_digest,
                stdin_bytes: wire.request_identity.stdin_bytes,
                request_digest: recomputed_request_digest,
            },
            mounts: wire.mounts,
            network: wire.network,
            environment: wire.environment,
            environment_values: wire.environment_values,
            resources: wire.resources,
            process: wire.process,
            process_session_ttl_seconds: wire.process_session_ttl_seconds,
            normalized_action_digest: wire.normalized_action_digest,
            risk: wire.risk,
            approval_mode: wire.approval_mode,
            legal_approval_scopes: wire.legal_approval_scopes,
            required_controls: wire.required_controls,
        })?;
        if plan.execution_plan_digest != wire.execution_plan_digest {
            bail!("persisted sandbox execution plan digest mismatch");
        }
        Ok(plan)
    }

    pub fn approved_resource_bindings(&self) -> Vec<&ResourceBinding> {
        let mut resources = vec![
            &self.input.authorization_root,
            &self.input.working_directory,
            &self.input.executable,
        ];
        resources.extend(self.input.inputs.iter());
        resources.extend(self.input.mounts.iter().map(MountRule::source));
        resources.sort_by(|left, right| {
            canonical_bytes(&left.to_canonical_value())
                .expect("validated binding canonicalizes")
                .cmp(
                    &canonical_bytes(&right.to_canonical_value())
                        .expect("validated binding canonicalizes"),
                )
        });
        resources.dedup_by(|left, right| *left == *right);
        resources
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SandboxRequestIdentityWireV1 {
    argv_digest: SecurityDigest,
    argc: u16,
    total_argv_bytes: u32,
    stdin_digest: SecurityDigest,
    stdin_bytes: u64,
    request_digest: SecurityDigest,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SandboxExecutionPlanPersistenceWireV1 {
    persistence_schema_revision: u16,
    execution_id: ExecutionIdentity,
    schema_revision: u16,
    policy_revision: String,
    workspace_id: String,
    session_id: String,
    task_id: String,
    origin: ExecutionOrigin,
    tool_name: String,
    tool_descriptor_digest: SecurityDigest,
    backend: BackendKind,
    backend_version: String,
    backend_attestation_digest: SecurityDigest,
    authorization_root: ResourceBinding,
    working_directory: ResourceBinding,
    executable: ResourceBinding,
    inputs: Vec<ResourceBinding>,
    request_identity: SandboxRequestIdentityWireV1,
    mounts: Vec<MountRule>,
    network: NetworkMode,
    environment: EnvironmentPolicy,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    environment_values: BTreeMap<String, String>,
    resources: ResourceLimits,
    process: ProcessPolicy,
    process_session_ttl_seconds: Option<u64>,
    normalized_action_digest: SecurityDigest,
    risk: RiskAssessment,
    approval_mode: ApprovalMode,
    legal_approval_scopes: BTreeSet<ApprovalScope>,
    required_controls: CapabilitySet,
    execution_plan_digest: SecurityDigest,
}

fn validate_plan(input: &SandboxExecutionPlanInput) -> Result<()> {
    if input.schema_revision != 1 {
        bail!("sandbox execution plan schema revision must be 1");
    }
    validate_text("policy revision", &input.policy_revision, 1024)?;
    validate_text("workspace ID", &input.workspace_id, 1024)?;
    validate_text("session ID", &input.session_id, 1024)?;
    validate_text("task ID", &input.task_id, 1024)?;
    validate_text("tool name", &input.tool_name, 128)?;
    validate_text("backend version", &input.backend_version, 1024)?;

    if !path_is_within(
        input.working_directory.display_path(),
        input.authorization_root.display_path(),
    ) {
        bail!("working directory is outside the authorization root");
    }
    if input
        .executable
        .resource_identity()
        .content_digest()
        .is_none()
        || input
            .inputs
            .iter()
            .any(|binding| binding.resource_identity().content_digest().is_none())
    {
        bail!("executable and inputs require immutable content digests");
    }

    let mut targets = HashSet::new();
    for mount in &input.mounts {
        if !targets.insert(mount.target()) {
            bail!("duplicate mount target");
        }
    }

    match input.process.mode {
        ExecutionMode::OneShot if input.process_session_ttl_seconds.is_some() => {
            bail!("one-shot plans cannot carry a process-session TTL")
        }
        ExecutionMode::ProcessSession
            if !matches!(
                input.process_session_ttl_seconds,
                Some(1..=MAX_PROCESS_SESSION_TTL_SECONDS)
            ) =>
        {
            bail!("process-session plans require a TTL within 1..=28800 seconds")
        }
        _ => {}
    }

    if matches!(input.approval_mode, ApprovalMode::Deny) {
        bail!("denied authority cannot become an execution plan");
    }
    if !input
        .legal_approval_scopes
        .iter()
        .all(|scope| input.approval_mode.legal_scopes().contains(scope))
    {
        bail!("execution plan contains a scope illegal for its approval mode");
    }
    if input.process.operation == ProcessOperationKind::OpaqueShell
        && input.risk.classes().contains(&RiskClass::WorkspaceWrite)
        && input.legal_approval_scopes != BTreeSet::from([ApprovalScope::Once])
    {
        bail!("opaque writable shell authority is once-only");
    }
    if input.process.operation == ProcessOperationKind::DocumentRender {
        validate_document_plan(input)?;
    }
    if input.process.operation == ProcessOperationKind::FixedProgram {
        validate_fixed_program_plan(input)?;
    }
    if input.process.operation == ProcessOperationKind::ShellReadOnly {
        validate_shell_readonly_plan(input)?;
    }

    match input.origin {
        ExecutionOrigin::Channel
        | ExecutionOrigin::Scheduler
        | ExecutionOrigin::LocalExecutable
        | ExecutionOrigin::McpStdio
            if input.backend != BackendKind::Docker =>
        {
            bail!("untrusted/background/local executable origins require Docker")
        }
        ExecutionOrigin::RemoteHttp
            if input.process.operation == ProcessOperationKind::DocumentRender => {}
        ExecutionOrigin::RemoteHttp | ExecutionOrigin::RemoteSse => {
            bail!("remote transports are outside the local sandbox execution plan")
        }
        _ => {}
    }

    match input.backend {
        BackendKind::Docker => validate_backend_identities(input, "snapshot")?,
        BackendKind::WindowsNative => validate_backend_identities(input, "windows")?,
        BackendKind::LinuxNative => validate_backend_identities(input, "linux")?,
        BackendKind::BrokeredInProcess | BackendKind::RemoteEgress | BackendKind::HostElevated => {
            bail!("backend is outside SandboxRuntimePort process execution")
        }
    }

    let mut required = vec![
        SandboxControl::FilesystemPolicy,
        SandboxControl::NetworkIsolation,
        SandboxControl::EnvironmentAllowlist,
        SandboxControl::SuspendedStart,
        SandboxControl::ProcessTreeContainment,
        SandboxControl::CpuLimit,
        SandboxControl::MemoryLimit,
        SandboxControl::PidsLimit,
        SandboxControl::DiskLimit,
        SandboxControl::WritableLayerLimit,
        SandboxControl::ScratchLimit,
        SandboxControl::WallClockLimit,
        SandboxControl::InputLimit,
        SandboxControl::OutputLimit,
        SandboxControl::ResourceIdentity,
    ];
    match input.backend {
        BackendKind::Docker => required.extend([
            SandboxControl::ReadOnlyRoot,
            SandboxControl::NoNewPrivileges,
            SandboxControl::RunAsNonRoot,
        ]),
        BackendKind::WindowsNative => required.push(SandboxControl::RestrictedIdentity),
        BackendKind::LinuxNative => required.extend([
            SandboxControl::NoNewPrivileges,
            SandboxControl::RunAsNonRoot,
        ]),
        _ => unreachable!("unsupported backends rejected above"),
    }
    if !input
        .required_controls
        .is_superset(&CapabilitySet::new(required))
    {
        bail!("sandbox execution plan is missing required controls");
    }
    for (name, value) in &input.environment_values {
        if !valid_environment_name(name) {
            bail!("environment variable value name must match ^[A-Z_][A-Z0-9_]{{0,127}}$");
        }
        if !input.environment.variable_names().contains(name) {
            bail!(
                "environment variable value must be declared in environment policy variable_names"
            );
        }
        if input.environment.secret_references().contains(name) {
            bail!("secret references cannot carry plaintext values in environment_values");
        }
        if value.len() > 4096 || value.chars().any(char::is_control) {
            bail!("environment variable values must be control-free and <= 4096 bytes");
        }
    }
    Ok(())
}

fn validate_fixed_program_plan(input: &SandboxExecutionPlanInput) -> Result<()> {
    if !matches!(
        input.origin,
        ExecutionOrigin::LocalInteractive | ExecutionOrigin::Acp
    ) || !matches!(
        input.backend,
        BackendKind::LinuxNative | BackendKind::WindowsNative
    ) || input.process.mode != ExecutionMode::OneShot
        || input.approval_mode == ApprovalMode::Allow
        || input
            .legal_approval_scopes
            .contains(&ApprovalScope::ExactRule)
    {
        bail!("fixed program execution requires local interactive/ACP native one-shot contract");
    }
    if input.risk.classes().contains(&RiskClass::WorkspaceWrite) {
        if input.approval_mode != ApprovalMode::ApproveOnce
            || input.legal_approval_scopes != BTreeSet::from([ApprovalScope::Once])
        {
            bail!("writable fixed program authority is once-only");
        }
        // A writable fixed program runs host-native and can modify the real
        // workspace. The plan (and therefore the approval card) must disclose a
        // writable `/workspace` mount; a read-only mount would misstate the risk.
        if !input.mounts.iter().any(|mount| {
            mount.target() == "/workspace" && mount.access() == MountAccess::ReadWrite
        }) {
            bail!("writable fixed program plans require a read-write /workspace mount");
        }
    } else if input.risk.classes() != &BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute])
        || input
            .mounts
            .iter()
            .any(|mount| mount.access() != MountAccess::ReadOnly)
    {
        bail!("read-only fixed program plans allow only Read + ProcessExecute and read-only mounts");
    }
    Ok(())
}

fn validate_shell_readonly_plan(input: &SandboxExecutionPlanInput) -> Result<()> {
    if !matches!(
        input.backend,
        BackendKind::LinuxNative | BackendKind::WindowsNative
    ) || input.process.mode != ExecutionMode::OneShot
        || input.process.allow_children
        || input.risk.classes() != &BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute])
        || !matches!(
            input.origin,
            ExecutionOrigin::LocalInteractive | ExecutionOrigin::Acp
        )
    {
        bail!("shell read-only plans require a native local one-shot read-only contract");
    }
    match input.approval_mode {
        ApprovalMode::Approve
            if input.origin == ExecutionOrigin::LocalInteractive
                && input.legal_approval_scopes
                    == BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session]) => {}
        ApprovalMode::ApproveOnce
            if input.legal_approval_scopes == BTreeSet::from([ApprovalScope::Once]) => {}
        _ => bail!("shell read-only approval mode/scopes do not match the origin contract"),
    }
    if input.resources.wall_clock_ms() > SHELL_DEFAULT_TIMEOUT_SECS * 1_000 {
        bail!(
            "shell read-only plans are capped at {SHELL_DEFAULT_TIMEOUT_SECS} seconds by the domain layer"
        );
    }
    Ok(())
}

fn validate_document_plan(input: &SandboxExecutionPlanInput) -> Result<()> {
    use crate::document_delivery::{document_resource_limits, DOCUMENT_EXECUTION_POLICY};
    let root = input
        .authorization_root
        .display_path()
        .trim_end_matches('/');
    let expected_request = SandboxRequestIdentity::from_normalized(
        &["/.zen-bundle/zen-agent-document-worker"],
        SecurityDigest::parse(
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        )?,
        0,
    )?;
    if input.origin != ExecutionOrigin::RemoteHttp
        || input.backend != BackendKind::Docker
        || input.policy_revision != DOCUMENT_EXECUTION_POLICY
        || input.tool_name != "document.export"
        || input.approval_mode != ApprovalMode::ApproveOnce
        || input.legal_approval_scopes != BTreeSet::from([ApprovalScope::Once])
        || input.process.mode != ExecutionMode::OneShot
        || !input.process.allow_children
        || !input.process.kill_process_tree
        || input.network != NetworkMode::None
        || input.environment != EnvironmentPolicy::empty()
        || !input.environment_values.is_empty()
        || input.resources != document_resource_limits()
        || input.request_identity != expected_request
        || input.working_directory.display_path() != format!("{root}/input")
        || input.executable.display_path() != format!("{root}/workload/zen-agent-document-worker")
        || input.inputs.len() != 1
        || input.inputs[0].display_path() != format!("{root}/input/report.json")
        || input.risk.classes() != &BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute])
        || input.mounts.len() != 2
    {
        bail!("document execution requires its fixed remote once-only contract");
    }
    let input_mount = input.mounts.iter().find(|m| m.target() == "/input");
    let output_mount = input.mounts.iter().find(|m| m.target() == "/output");
    if !input_mount.is_some_and(|m| {
        m.source() == &input.working_directory
            && m.access() == MountAccess::ReadOnly
            && m.max_bytes().is_none()
            && m.max_files().is_none()
    }) || !output_mount.is_some_and(|m| {
        m.source() == &input.authorization_root
            && m.access() == MountAccess::ReadWrite
            && m.max_bytes() == Some(16 * 1024 * 1024)
            && m.max_files() == Some(22)
    }) {
        bail!("document execution exposes only its fixed input and bounded output");
    }
    Ok(())
}

fn validate_backend_identities(input: &SandboxExecutionPlanInput, expected: &str) -> Result<()> {
    let mut bindings = vec![
        &input.authorization_root,
        &input.working_directory,
        &input.executable,
    ];
    bindings.extend(input.inputs.iter());
    bindings.extend(input.mounts.iter().map(MountRule::source));
    let valid = bindings.into_iter().all(|binding| {
        matches!(
            (expected, binding.resource_identity().platform()),
            ("snapshot", PlatformResourceIdentity::Snapshot { .. })
                | ("windows", PlatformResourceIdentity::Windows { .. })
                | ("linux", PlatformResourceIdentity::Linux { .. })
        )
    });
    if !valid {
        bail!("resource identity does not match selected sandbox backend");
    }
    Ok(())
}

fn plan_canonical_value(input: &SandboxExecutionPlanInput) -> CanonicalJsonValue {
    let mut fields = vec![
        ("approval_mode", string(input.approval_mode.as_str())),
        (
            "authorization_root",
            input.authorization_root.to_canonical_value(),
        ),
        (
            "backend_attestation_digest",
            string(input.backend_attestation_digest.as_str()),
        ),
        ("backend", string(input.backend.as_str())),
        ("backend_version", string(&input.backend_version)),
        ("environment", input.environment.to_canonical_value()),
        ("executable", input.executable.to_canonical_value()),
        ("execution_id", string(input.execution_id.to_string())),
        (
            "inputs",
            CanonicalJsonValue::Array(
                input
                    .inputs
                    .iter()
                    .map(ResourceBinding::to_canonical_value)
                    .collect(),
            ),
        ),
        (
            "legal_approval_scopes",
            canonical_strings(
                input
                    .legal_approval_scopes
                    .iter()
                    .map(|scope| scope.as_str()),
            ),
        ),
        (
            "mounts",
            CanonicalJsonValue::Array(
                input
                    .mounts
                    .iter()
                    .map(MountRule::to_canonical_value)
                    .collect(),
            ),
        ),
        ("network", string(input.network.as_str())),
        (
            "normalized_action_digest",
            string(input.normalized_action_digest.as_str()),
        ),
        ("origin", string(input.origin.as_str())),
        ("policy_revision", string(&input.policy_revision)),
        ("process", input.process.to_canonical_value()),
        (
            "request_identity",
            input.request_identity.to_canonical_value(),
        ),
        (
            "required_controls",
            input.required_controls.to_canonical_value(),
        ),
        ("resources", input.resources.to_canonical_value()),
        (
            "risk",
            object(vec![
                (
                    "classes",
                    canonical_strings(input.risk.classes().iter().map(|class| class.as_str())),
                ),
                (
                    "reason_codes",
                    canonical_strings(input.risk.reason_codes().iter()),
                ),
            ]),
        ),
        ("schema_revision", integer(input.schema_revision as u64)),
        ("session_id", string(&input.session_id)),
        ("task_id", string(&input.task_id)),
        (
            "tool_descriptor_digest",
            string(input.tool_descriptor_digest.as_str()),
        ),
        ("tool_name", string(&input.tool_name)),
        (
            "working_directory",
            input.working_directory.to_canonical_value(),
        ),
        ("workspace_id", string(&input.workspace_id)),
    ];
    if let Some(ttl) = input.process_session_ttl_seconds {
        fields.push(("process_session_ttl_seconds", integer(ttl)));
    }
    if !input.environment_values.is_empty() {
        fields.push((
            "environment_values",
            object(
                input
                    .environment_values
                    .iter()
                    .map(|(k, v)| (k.as_str(), string(v))),
            ),
        ));
    }
    object(fields)
}

fn validate_text(label: &str, value: &str, max_bytes: usize) -> Result<()> {
    if value.is_empty()
        || value.len() > max_bytes
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        bail!("{label} must be trimmed, control-free, and 1..={max_bytes} bytes");
    }
    Ok(())
}

fn valid_environment_name(value: &str) -> bool {
    if value.is_empty() || value.len() > 128 {
        return false;
    }
    let mut bytes = value.bytes();
    matches!(bytes.next(), Some(b'A'..=b'Z' | b'_'))
        && bytes.all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

fn normalize_path(value: &str) -> String {
    let normalized = value.replace('\\', "/");
    if normalized.len() > 1 {
        normalized.trim_end_matches('/').to_owned()
    } else {
        normalized
    }
}

fn is_absolute_path(value: &str) -> bool {
    let value = normalize_path(value);
    value.starts_with('/')
        || (value.len() >= 3
            && value.as_bytes()[1] == b':'
            && value.as_bytes()[2] == b'/'
            && value.as_bytes()[0].is_ascii_alphabetic())
}

fn is_normalized_path(value: &str) -> bool {
    if value.contains('\\') || (value.len() > 1 && value.ends_with('/')) || value.contains("//") {
        return false;
    }
    if value.len() >= 3 && value.as_bytes()[1] == b':' && !value.as_bytes()[0].is_ascii_uppercase()
    {
        return false;
    }
    let path = if value.len() >= 3 && value.as_bytes()[1] == b':' {
        &value[3..]
    } else {
        value.trim_start_matches('/')
    };
    !path
        .split('/')
        .any(|component| component == "." || component == "..")
}

fn path_is_within(candidate: &str, root: &str) -> bool {
    let candidate = normalize_path(candidate);
    let root = normalize_path(root);
    candidate == root
        || candidate
            .strip_prefix(&root)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn optional_limit_within(requested: Option<u64>, ceiling: Option<u64>) -> bool {
    match (requested, ceiling) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(requested), Some(ceiling)) => requested <= ceiling,
    }
}

fn integer(value: u64) -> CanonicalJsonValue {
    CanonicalJsonValue::Integer(
        CanonicalInteger::new(i64::try_from(value).expect("security integer fits i64"))
            .expect("security integer is I-JSON safe"),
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

fn canonical_strings<T>(values: impl IntoIterator<Item = T>) -> CanonicalJsonValue
where
    T: AsRef<str>,
{
    canonical_set(
        values
            .into_iter()
            .map(|value| string(value.as_ref()))
            .collect(),
    )
    .expect("validated unique string set canonicalizes")
}

#[cfg(test)]
mod sandbox_plan_tests {
    use super::*;

    fn digest(fill: char) -> SecurityDigest {
        SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64)))
            .expect("test digest")
    }

    fn windows_binding(path: &str, id: u64) -> ResourceBinding {
        ResourceBinding::new(
            path,
            ResourceIdentity::windows(42, format!("{id:032x}"), None, Some(digest('a')))
                .expect("windows identity"),
        )
        .expect("windows binding")
    }

    fn native_controls() -> CapabilitySet {
        CapabilitySet::new([
            SandboxControl::FilesystemPolicy,
            SandboxControl::NetworkIsolation,
            SandboxControl::EnvironmentAllowlist,
            SandboxControl::SuspendedStart,
            SandboxControl::ProcessTreeContainment,
            SandboxControl::CpuLimit,
            SandboxControl::MemoryLimit,
            SandboxControl::PidsLimit,
            SandboxControl::DiskLimit,
            SandboxControl::WritableLayerLimit,
            SandboxControl::ScratchLimit,
            SandboxControl::WallClockLimit,
            SandboxControl::InputLimit,
            SandboxControl::OutputLimit,
            SandboxControl::ResourceIdentity,
            SandboxControl::RestrictedIdentity,
        ])
    }

    fn fixed_program_plan(
        write: bool,
        workspace_mount: MountAccess,
    ) -> SandboxExecutionPlanInput {
        let root = windows_binding("C:/repo", 1);
        let executable = windows_binding("C:/tools/anim.exe", 2);
        let (risk_classes, reason, approval_mode, legal_scopes, tool_name) = if write {
            (
                BTreeSet::from([RiskClass::ProcessExecute, RiskClass::WorkspaceWrite]),
                "sandbox.fixed_program.write",
                ApprovalMode::ApproveOnce,
                BTreeSet::from([ApprovalScope::Once]),
                "native.program.run:anim:write",
            )
        } else {
            (
                BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]),
                "sandbox.fixed_program.read",
                ApprovalMode::Approve,
                BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session]),
                "native.program.run:anim:read",
            )
        };
        let mounts = match workspace_mount {
            MountAccess::ReadOnly => vec![MountRule::new(
                root.clone(),
                "/workspace",
                MountAccess::ReadOnly,
                None,
                None,
            )
            .expect("read-only mount")],
            MountAccess::ReadWrite => vec![MountRule::new(
                root.clone(),
                "/workspace",
                MountAccess::ReadWrite,
                Some(64 * 1024 * 1024),
                Some(1000),
            )
            .expect("read-write mount")],
        };
        SandboxExecutionPlanInput {
            execution_id: ExecutionIdentity::parse("00000000-0000-4000-8000-000000000003")
                .expect("execution id"),
            schema_revision: 1,
            policy_revision: if write {
                "v0.30.1-fixed-program-write-v1".to_owned()
            } else {
                "v0.30.0-fixed-program-readonly-v1".to_owned()
            },
            workspace_id: "ws-personal".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            origin: ExecutionOrigin::LocalInteractive,
            tool_name: tool_name.to_owned(),
            tool_descriptor_digest: digest('1'),
            backend: BackendKind::WindowsNative,
            backend_version: "native-local-v1".to_owned(),
            backend_attestation_digest: digest('2'),
            authorization_root: root.clone(),
            working_directory: root,
            executable,
            inputs: Vec::new(),
            request_identity: SandboxRequestIdentity::from_normalized(
                &["C:/tools/anim.exe", "--json", "shot", "generate"],
                digest('d'),
                0,
            )
            .expect("request identity"),
            mounts,
            network: NetworkMode::None,
            environment: EnvironmentPolicy::empty(),
            environment_values: BTreeMap::new(),
            resources: ResourceLimits::bounded_defaults(),
            process: ProcessPolicy {
                operation: ProcessOperationKind::FixedProgram,
                mode: ExecutionMode::OneShot,
                allow_children: true,
                kill_process_tree: true,
            },
            process_session_ttl_seconds: None,
            normalized_action_digest: digest('3'),
            risk: RiskAssessment::new(risk_classes, [reason]).expect("risk assessment"),
            approval_mode,
            legal_approval_scopes: legal_scopes,
            required_controls: native_controls(),
        }
    }

    fn shell_readonly_plan(resources: ResourceLimits) -> SandboxExecutionPlanInput {
        let root = windows_binding("C:/repo", 1);
        let executable = windows_binding("C:/Windows/System32/cmd.exe", 2);
        SandboxExecutionPlanInput {
            execution_id: ExecutionIdentity::parse("00000000-0000-4000-8000-000000000004")
                .expect("execution id"),
            schema_revision: 1,
            policy_revision: "v0.31.2-shell-readonly-v1".to_owned(),
            workspace_id: "ws-personal".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            origin: ExecutionOrigin::LocalInteractive,
            tool_name: "native.shell.run".to_owned(),
            tool_descriptor_digest: digest('4'),
            backend: BackendKind::WindowsNative,
            backend_version: "native-local-v1".to_owned(),
            backend_attestation_digest: digest('5'),
            authorization_root: root.clone(),
            working_directory: root.clone(),
            executable,
            inputs: Vec::new(),
            request_identity: SandboxRequestIdentity::from_normalized(
                &["C:/Windows/System32/cmd.exe", "/C", "dir"],
                digest('d'),
                0,
            )
            .expect("request identity"),
            mounts: vec![
                MountRule::new(root, "/workspace", MountAccess::ReadOnly, None, None)
                    .expect("read-only mount"),
            ],
            network: NetworkMode::None,
            environment: EnvironmentPolicy::empty(),
            environment_values: BTreeMap::new(),
            resources,
            process: ProcessPolicy {
                operation: ProcessOperationKind::ShellReadOnly,
                mode: ExecutionMode::OneShot,
                allow_children: false,
                kill_process_tree: true,
            },
            process_session_ttl_seconds: None,
            normalized_action_digest: digest('6'),
            risk: RiskAssessment::new(
                [RiskClass::Read, RiskClass::ProcessExecute],
                ["sandbox.shell.read_only"],
            )
            .expect("risk assessment"),
            approval_mode: ApprovalMode::Approve,
            legal_approval_scopes: BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session]),
            required_controls: native_controls(),
        }
    }

    #[test]
    fn resource_limits_with_timeout_seconds_and_shell_readonly_domain_cap() {
        for seconds in 1..=600 {
            let limits = ResourceLimits::bounded_defaults()
                .with_timeout_seconds(seconds)
                .unwrap_or_else(|error| {
                    panic!("timeout_seconds={seconds} must be accepted: {error}")
                });
            assert_eq!(limits.wall_clock_ms(), seconds * 1_000);
        }
        assert!(
            ResourceLimits::bounded_defaults()
                .with_timeout_seconds(0)
                .is_err(),
            "0s is below the shell timeout floor"
        );
        assert!(
            ResourceLimits::bounded_defaults()
                .with_timeout_seconds(601)
                .is_err(),
            "601s exceeds the shell timeout ceiling"
        );
        assert_eq!(SHELL_DEFAULT_TIMEOUT_SECS, 120);
        assert_eq!(SHELL_MAX_TIMEOUT_SECS, 600);

        SandboxExecutionPlan::new(shell_readonly_plan(
            ResourceLimits::bounded_defaults()
                .with_timeout_seconds(SHELL_DEFAULT_TIMEOUT_SECS)
                .expect("120s default shell timeout"),
        ))
        .expect("a ShellReadOnly plan at the 120s domain cap stays valid");

        let error = SandboxExecutionPlan::new(shell_readonly_plan(
            ResourceLimits::bounded_defaults()
                .with_timeout_seconds(121)
                .expect("121s is within the global resource ceiling"),
        ))
        .expect_err("a ShellReadOnly plan above 120s must be rejected by the domain layer")
        .to_string();
        assert!(
            error.contains("120") && error.contains("shell read-only"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn sandbox_plan_accepts_read_fixed_program_with_read_only_workspace_mount() {
        SandboxExecutionPlan::new(fixed_program_plan(false, MountAccess::ReadOnly))
            .expect("read-only fixed program plans stay valid");
    }

    #[test]
    fn sandbox_plan_accepts_write_fixed_program_with_read_write_workspace_mount() {
        SandboxExecutionPlan::new(fixed_program_plan(true, MountAccess::ReadWrite))
            .expect("writable fixed program plans require a bounded read-write /workspace mount");
    }

    #[test]
    fn sandbox_plan_rejects_write_fixed_program_with_read_only_workspace_mount() {
        let error = SandboxExecutionPlan::new(fixed_program_plan(true, MountAccess::ReadOnly))
            .expect_err("a writable fixed program plan must disclose a writable /workspace mount")
            .to_string();
        assert!(
            error.contains("read-write /workspace mount"),
            "unexpected error: {error}"
        );
    }
}
