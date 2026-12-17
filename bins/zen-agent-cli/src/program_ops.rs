//! Pure local operator helpers for `<profile>/programs.toml`.
//!
//! These never launch a daemon or connect to a server: operators use them
//! explicitly after upgrading a managed CLI binary or schema.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use anyhow::Result;
use sha2::{Digest, Sha256};

const MAX_CONFIG_FILE_BYTES: u64 = 1024 * 1024;
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProgramDigestRefreshReport {
    pub program_id: String,
    pub executable: String,
    pub old_sha256: String,
    pub new_sha256: String,
    pub changed: bool,
    pub toml_path: String,
    pub restart_notice: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProgramSchemaClassificationConflict {
    pub subcommand: String,
    pub configured: String,
    pub schema_expected: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProgramSchemaValidationReport {
    pub program_id: String,
    pub ok: bool,
    pub missing_in_schema: Vec<String>,
    pub extra_in_schema: Vec<String>,
    pub classification_conflicts: Vec<ProgramSchemaClassificationConflict>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contract_issues: Vec<String>,
}

fn is_symlink_or_reparse(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn is_valid_program_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn normalize_subcommand_key(raw: &str) -> Option<String> {
    if raw.chars().any(char::is_control) {
        return None;
    }
    let tokens: Vec<&str> = raw.split_ascii_whitespace().collect();
    if tokens.is_empty() || tokens.iter().any(|token| token.starts_with('-')) {
        return None;
    }
    Some(tokens.join(" "))
}

fn read_regular_non_symlink_text(path: &Path, label: &str) -> Result<String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|err| anyhow::anyhow!("{label} unavailable: {err}"))?;
    anyhow::ensure!(
        !is_symlink_or_reparse(&meta) && meta.is_file(),
        "{label} must be a regular non-symlink file"
    );
    anyhow::ensure!(
        meta.len() <= MAX_CONFIG_FILE_BYTES,
        "{label} exceeds maximum byte size"
    );
    Ok(std::fs::read_to_string(path)?)
}

fn sha256_file_digest_string(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

pub fn refresh_program_digest_in_toml(
    toml_path: &Path,
    program_id: &str,
) -> Result<ProgramDigestRefreshReport> {
    anyhow::ensure!(
        is_valid_program_id(program_id),
        "program_id `{program_id}` is invalid"
    );
    let raw = read_regular_non_symlink_text(toml_path, "programs.toml")?;
    let mut doc: toml::Table = raw.parse().map_err(|error: toml::de::Error| {
        anyhow::anyhow!(
            "programs.toml parse error: {}",
            sanitize_toml_error_message(&error.to_string())
        )
    })?;
    let programs_table = doc
        .get_mut("programs")
        .and_then(toml::Value::as_table_mut)
        .ok_or_else(|| anyhow::anyhow!("programs table missing from programs.toml"))?;
    let entry_table = programs_table
        .get_mut(program_id)
        .and_then(toml::Value::as_table_mut)
        .ok_or_else(|| anyhow::anyhow!("program `{program_id}` is not registered"))?;
    let executable = entry_table
        .get("executable")
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("program `{program_id}` has no executable path"))?;
    let old_sha256 = entry_table
        .get("executable_sha256")
        .and_then(toml::Value::as_str)
        .unwrap_or_default()
        .to_owned();

    let exe_path = Path::new(&executable);
    let exe_meta = std::fs::symlink_metadata(exe_path)
        .map_err(|err| anyhow::anyhow!("executable `{executable}` unavailable: {err}"))?;
    anyhow::ensure!(
        !is_symlink_or_reparse(&exe_meta) && exe_meta.is_file(),
        "executable `{executable}` must be a regular non-symlink file"
    );
    let new_sha256 = sha256_file_digest_string(exe_path)?;
    let changed = old_sha256 != new_sha256;

    if changed {
        entry_table.insert(
            "executable_sha256".to_owned(),
            toml::Value::String(new_sha256.clone()),
        );
        let serialized = toml::to_string_pretty(&doc)?;
        let parent = toml_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = toml_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("programs.toml");
        let temp_path = parent.join(format!(
            ".{file_name}.{}.tmp",
            uuid::Uuid::new_v4().simple()
        ));
        let write_result: Result<()> = (|| {
            use std::io::Write;
            let mut temp = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&temp_path)?;
            temp.write_all(serialized.as_bytes())?;
            temp.sync_all()?;
            drop(temp);
            std::fs::rename(&temp_path, toml_path)?;
            Ok(())
        })();
        if let Err(err) = write_result {
            let _ = std::fs::remove_file(&temp_path);
            return Err(err);
        }
    }

    Ok(ProgramDigestRefreshReport {
        program_id: program_id.to_owned(),
        executable,
        old_sha256,
        new_sha256,
        changed,
        toml_path: toml_path.display().to_string(),
        restart_notice:
            "Restart zen-personal daemon for the updated executable digest to take effect."
                .to_owned(),
    })
}

fn parse_schema_subcommand_path(
    entry: &serde_json::Map<String, serde_json::Value>,
) -> Result<Option<String>> {
    let raw = match entry
        .get("path")
        .or_else(|| entry.get("name"))
        .or_else(|| entry.get("commandPath"))
    {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str().map(str::to_owned).ok_or_else(|| {
                    anyhow::anyhow!("schema command path array must contain strings")
                })
            })
            .collect::<Result<Vec<_>>>()?
            .join(" "),
        _ => anyhow::bail!(
            "schema command entry missing string/array `path`, `name`, or `commandPath`"
        ),
    };
    if raw
        .split_ascii_whitespace()
        .any(|token| token.starts_with('-'))
    {
        return Ok(None);
    }
    normalize_subcommand_key(&raw)
        .map(Some)
        .ok_or_else(|| anyhow::anyhow!("schema command `{raw}` is not a valid subcommand"))
}

fn parse_schema_side_effect_class(
    entry: &serde_json::Map<String, serde_json::Value>,
    command_name: &str,
) -> Result<&'static str> {
    if let Some(raw) = entry
        .get("classification")
        .and_then(serde_json::Value::as_str)
    {
        return match raw.trim().to_ascii_lowercase().as_str() {
            "read" | "read_only" | "readonly" => Ok("read"),
            "write" | "mutating" => Ok("write"),
            other => anyhow::bail!(
                "schema command `{command_name}` has unrecognized classification `{other}`"
            ),
        };
    }
    if let Some(side_effects) = entry
        .get("sideEffects")
        .or_else(|| entry.get("side_effects"))
    {
        match side_effects {
            serde_json::Value::String(raw) => {
                return match raw.trim().to_ascii_lowercase().as_str() {
                    "none" | "read" | "read_only" | "readonly" => Ok("read"),
                    "write" | "mutating" | "external_write" | "state_changing" => Ok("write"),
                    other => anyhow::bail!(
                        "schema command `{command_name}` has unrecognized sideEffects `{other}`"
                    ),
                };
            }
            serde_json::Value::Bool(mutating) => {
                return Ok(if *mutating { "write" } else { "read" });
            }
            serde_json::Value::Array(items) => {
                let mut is_write = false;
                for item in items {
                    let text = item.as_str().ok_or_else(|| {
                        anyhow::anyhow!(
                            "schema command `{command_name}` sideEffects array must contain strings"
                        )
                    })?;
                    match text.trim().to_ascii_lowercase().as_str() {
                        "none" | "read" | "read_only" | "readonly" => {}
                        _ => is_write = true,
                    }
                }
                return Ok(if is_write { "write" } else { "read" });
            }
            _ => anyhow::bail!("schema command `{command_name}` has invalid sideEffects field"),
        }
    }
    if let Some(raw) = entry.get("sideEffect") {
        return match raw {
            serde_json::Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
                "none" | "read" | "read_only" | "readonly" | "preview" => Ok("read"),
                "write" | "mutating" | "external_write" | "state_changing" | "local_write"
                | "commit" | "approve" | "generate" | "delete" | "orchestrate" => Ok("write"),
                other => anyhow::bail!(
                    "schema command `{command_name}` has unrecognized sideEffect `{other}`"
                ),
            },
            serde_json::Value::Bool(mutating) => Ok(if *mutating { "write" } else { "read" }),
            _ => anyhow::bail!("schema command `{command_name}` has invalid sideEffect field"),
        };
    }
    if let Some(mutating) = entry.get("mutating").and_then(serde_json::Value::as_bool) {
        return Ok(if mutating { "write" } else { "read" });
    }
    if let Some(read_only) = entry
        .get("readOnly")
        .or_else(|| entry.get("read_only"))
        .and_then(serde_json::Value::as_bool)
    {
        return Ok(if read_only { "read" } else { "write" });
    }
    anyhow::bail!(
        "schema command `{command_name}` lacks classification/sideEffects/mutating/readOnly"
    )
}

pub fn validate_program_against_schema(
    toml_path: &Path,
    program_id: &str,
    schema_path: &Path,
) -> Result<ProgramSchemaValidationReport> {
    validate_program_schema(toml_path, program_id, schema_path, false)
}

fn validate_program_schema(
    toml_path: &Path,
    program_id: &str,
    schema_path: &Path,
    animation_preflight: bool,
) -> Result<ProgramSchemaValidationReport> {
    anyhow::ensure!(
        is_valid_program_id(program_id),
        "program_id `{program_id}` is invalid"
    );
    let toml_raw = read_regular_non_symlink_text(toml_path, "programs.toml")?;
    let doc: toml::Table = toml_raw.parse().map_err(|error: toml::de::Error| {
        anyhow::anyhow!(
            "programs.toml parse error: {}",
            sanitize_toml_error_message(&error.to_string())
        )
    })?;
    let entry = doc
        .get("programs")
        .and_then(toml::Value::as_table)
        .and_then(|programs| programs.get(program_id))
        .and_then(toml::Value::as_table)
        .ok_or_else(|| anyhow::anyhow!("program `{program_id}` is not registered"))?;
    let subcommands_table = entry
        .get("subcommands")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| anyhow::anyhow!("program `{program_id}` has no subcommands table"))?;
    let mut configured: BTreeMap<String, &'static str> = BTreeMap::new();
    for (raw_cmd, raw_val) in subcommands_table {
        let raw_class = raw_val
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("configured subcommand `{raw_cmd}` must be a string"))?;
        let cmd = normalize_subcommand_key(raw_cmd)
            .ok_or_else(|| anyhow::anyhow!("configured subcommand `{raw_cmd}` is invalid"))?;
        let class = match raw_class.trim().to_ascii_lowercase().as_str() {
            "read" => "read",
            "write" => "write",
            other => anyhow::bail!("configured subcommand `{cmd}` has invalid class `{other}`"),
        };
        if configured.insert(cmd.clone(), class).is_some() {
            anyhow::bail!("duplicate configured subcommand `{cmd}`");
        }
    }

    let schema_raw = read_regular_non_symlink_text(schema_path, "schema file")?;
    let schema_json: serde_json::Value = serde_json::from_str(&schema_raw)?;
    let commands = schema_json
        .get("commands")
        .and_then(serde_json::Value::as_array)
        .or_else(|| schema_json.as_array())
        .ok_or_else(|| anyhow::anyhow!("schema JSON must contain a `commands` array"))?;
    anyhow::ensure!(
        !commands.is_empty(),
        "schema `commands` array must not be empty"
    );

    let mut schema_map: BTreeMap<String, &'static str> = BTreeMap::new();
    for item in commands {
        let obj = item
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("schema command entry must be a JSON object"))?;
        let Some(name) = parse_schema_subcommand_path(obj)? else {
            continue;
        };
        let mut expected = parse_schema_side_effect_class(obj, &name)?;
        // Historical Animation schema marks operation reconcile read although dispatch may replay writes.
        if program_id == "anim" && name == "operation reconcile" {
            expected = "write";
        }
        if schema_map.insert(name.clone(), expected).is_some() {
            anyhow::bail!("duplicate schema subcommand `{name}`");
        }
    }

    let mut missing_in_schema = Vec::new();
    let mut classification_conflicts = Vec::new();
    for (cmd, configured_class) in &configured {
        match schema_map.get(cmd) {
            None => missing_in_schema.push(cmd.clone()),
            Some(schema_expected) if schema_expected != configured_class => {
                classification_conflicts.push(ProgramSchemaClassificationConflict {
                    subcommand: cmd.clone(),
                    configured: (*configured_class).to_owned(),
                    schema_expected: (*schema_expected).to_owned(),
                });
            }
            Some(_) => {}
        }
    }
    let extra_in_schema: Vec<String> = schema_map
        .keys()
        .filter(|cmd| !configured.contains_key(*cmd))
        .cloned()
        .collect();
    let mut contract_issues = Vec::new();
    if program_id == "anim" {
        for command in ["pipeline recover", "operation reconcile"] {
            match configured.get(command).copied() {
                Some("write") => {}
                Some(_) => contract_issues.push(format!("programs.toml: {command} must be write")),
                None if animation_preflight && command == "pipeline recover" => {
                    contract_issues.push(format!("programs.toml: missing {command}"));
                }
                None => {}
            }
        }
        if animation_preflight {
            match schema_map.get("pipeline recover").copied() {
                Some("write") => {}
                Some(_) => {
                    contract_issues.push("schema: pipeline recover must be write".to_owned())
                }
                None => contract_issues.push("schema: missing pipeline recover".to_owned()),
            }
        }
    }
    let ok = missing_in_schema.is_empty()
        && classification_conflicts.is_empty()
        && contract_issues.is_empty();

    Ok(ProgramSchemaValidationReport {
        program_id: program_id.to_owned(),
        ok,
        missing_in_schema,
        extra_in_schema,
        classification_conflicts,
        contract_issues,
    })
}

fn sanitize_toml_error_message(error: &str) -> String {
    let first_line = error.lines().next().unwrap_or("TOML parse error").trim();
    if first_line.is_empty() {
        "TOML parse error".to_owned()
    } else {
        first_line.chars().take(240).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProgramDoctorCheck {
    pub name: String,
    pub status: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProgramDoctorReport {
    pub program_id: String,
    pub ok: bool,
    pub checks: Vec<ProgramDoctorCheck>,
    pub toml_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_file: Option<String>,
}

#[async_trait::async_trait]
pub trait ProgramDoctorSecretProbe: Send + Sync {
    async fn secret_available(&self, secret_ref: &str) -> Result<bool>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ProtectedProgramDoctorSecretProbe;

#[async_trait::async_trait]
impl ProgramDoctorSecretProbe for ProtectedProgramDoctorSecretProbe {
    async fn secret_available(&self, secret_ref: &str) -> Result<bool> {
        use zen_agent_client::ProtectedSecretBackend;
        let backend = zen_agent_client::KeyringProtectedSecretBackend;
        let account = format!("program:{secret_ref}");
        match backend.get_secret(&account).await {
            Ok(Some(value)) => Ok(!value.trim().is_empty()),
            Ok(None) => Ok(false),
            Err(_) => Err(anyhow::anyhow!("protected credential backend unavailable")),
        }
    }
}

#[derive(Debug, Clone)]
struct DoctorProgramSubject {
    executable: String,
    declared_sha256: String,
    config_dir: Option<String>,
    secret_env: Vec<(String, String)>,
}

impl DoctorProgramSubject {
    fn from_raw_toml(doc: &toml::Table, program_id: &str) -> Self {
        let entry = doc
            .get("programs")
            .and_then(toml::Value::as_table)
            .and_then(|programs| programs.get(program_id))
            .and_then(toml::Value::as_table);
        let string_field = |key: &str| {
            entry
                .and_then(|table| table.get(key))
                .and_then(toml::Value::as_str)
                .map(str::to_owned)
        };
        Self {
            executable: string_field("executable").unwrap_or_default(),
            declared_sha256: string_field("executable_sha256").unwrap_or_default(),
            config_dir: string_field("config_dir"),
            // Raw TOML is only used for non-credential diagnostics.
            secret_env: Vec::new(),
        }
    }
}

fn doctor_check(
    name: &str,
    status: &str,
    message: impl Into<String>,
    suggestion: Option<String>,
) -> ProgramDoctorCheck {
    ProgramDoctorCheck {
        name: name.to_owned(),
        status: status.to_owned(),
        message: message.into(),
        suggestion,
    }
}

pub async fn diagnose_program_in_toml(
    toml_path: &Path,
    program_id: &str,
    schema_file: Option<&Path>,
    secret_probe: &dyn ProgramDoctorSecretProbe,
) -> Result<ProgramDoctorReport> {
    let mut checks = Vec::new();
    let finish = |checks: Vec<ProgramDoctorCheck>| ProgramDoctorReport {
        program_id: program_id.to_owned(),
        ok: checks.iter().all(|check| check.status != "fail"),
        checks,
        toml_path: toml_path.display().to_string(),
        schema_file: schema_file.map(|path| path.display().to_string()),
    };
    if !is_valid_program_id(program_id) {
        checks.push(doctor_check(
            "config",
            "fail",
            "program.config.id_invalid: program_id is invalid",
            None,
        ));
        return Ok(finish(checks));
    }
    let snapshot = zen_agent_adapters::load_program_registry_from_toml(
        toml_path,
        zen_agent_adapters::ProgramRegistryLimits::default(),
    )
    .map_err(|error| {
        anyhow::anyhow!(
            "programs.toml load failed: {}",
            sanitize_toml_error_message(&error.to_string())
        )
    })?;
    let subject = if snapshot.diagnostics.is_empty() {
        let Some(registration) = snapshot.programs.get(program_id) else {
            checks.push(doctor_check(
                "config",
                "fail",
                format!("program.config.program_missing: program `{program_id}` is not registered"),
                Some(format!("Declare [programs.{program_id}] in programs.toml.")),
            ));
            return Ok(finish(checks));
        };
        checks.push(doctor_check(
            "config",
            "pass",
            "programs.toml parsed and validated by the shared registry validator",
            None,
        ));
        DoctorProgramSubject {
            executable: registration.executable.clone(),
            declared_sha256: registration.executable_sha256.as_str().to_owned(),
            config_dir: registration.config_dir.clone(),
            secret_env: registration
                .secret_env
                .iter()
                .map(|(name, secret_ref)| (name.clone(), secret_ref.clone()))
                .collect(),
        }
    } else {
        let diagnostic = snapshot
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.program_id.as_deref() == Some(program_id))
            .or_else(|| snapshot.diagnostics.first())
            .expect("non-empty diagnostics");
        checks.push(doctor_check(
            "config",
            "fail",
            format!(
                "{}: {}",
                diagnostic.reason_code,
                sanitize_toml_error_message(&diagnostic.message)
            ),
            Some("Fix the reported programs.toml validation error(s), then rerun zen program doctor.".to_owned()),
        ));
        let raw = match read_regular_non_symlink_text(toml_path, "programs.toml") {
            Ok(raw) => raw,
            Err(_) => return Ok(finish(checks)),
        };
        match raw.parse::<toml::Table>() {
            Ok(doc) => DoctorProgramSubject::from_raw_toml(&doc, program_id),
            Err(_) => return Ok(finish(checks)),
        }
    };

    let exe_path = Path::new(&subject.executable);
    let exe_ready = match std::fs::symlink_metadata(exe_path) {
        Ok(meta)
            if !is_symlink_or_reparse(&meta)
                && meta.is_file()
                && std::fs::canonicalize(exe_path).is_ok() =>
        {
            checks.push(doctor_check(
                "executable_path",
                "pass",
                "executable is an existing regular non-symlink absolute file",
                None,
            ));
            true
        }
        Ok(_) => {
            checks.push(doctor_check(
                "executable_path",
                "fail",
                "program.config.executable_invalid: executable must be a regular non-symlink file",
                Some(
                    "Point executable at the real binary file (no symlink or reparse point)."
                        .to_owned(),
                ),
            ));
            false
        }
        Err(error) => {
            checks.push(doctor_check(
                "executable_path",
                "fail",
                format!("program.config.executable_invalid: executable is unreadable: {error}"),
                Some(
                    "Install the executable at the configured path, then rerun zen program doctor."
                        .to_owned(),
                ),
            ));
            false
        }
    };
    if exe_ready {
        match sha256_file_digest_string(exe_path) {
            Ok(actual) if actual == subject.declared_sha256 => checks.push(doctor_check(
                "executable_digest",
                "pass",
                "executable SHA-256 matches executable_sha256",
                None,
            )),
            Ok(_) => checks.push(doctor_check(
                "executable_digest",
                "fail",
                "program.config.executable_digest_invalid: executable SHA-256 digest does not match executable_sha256",
                Some(format!(
                    "Run `zen program refresh-digest {program_id}` to update executable_sha256, then restart the daemon."
                )),
            )),
            Err(error) => checks.push(doctor_check(
                "executable_digest",
                "fail",
                format!("program.config.executable_digest_invalid: failed to hash executable: {error}"),
                Some(format!(
                    "Verify executable readability, then run `zen program refresh-digest {program_id}`."
                )),
            )),
        }
    } else {
        checks.push(doctor_check(
            "executable_digest",
            "fail",
            "program.config.executable_digest_invalid: executable is unavailable for hashing",
            Some(format!(
                "Restore the executable, then run `zen program refresh-digest {program_id}` if the binary changed."
            )),
        ));
    }
    match subject.config_dir.as_deref() {
        Some(dir) => {
            let dir_ready = std::fs::symlink_metadata(dir)
                .is_ok_and(|meta| !is_symlink_or_reparse(&meta) && meta.is_dir());
            if dir_ready {
                checks.push(doctor_check(
                    "config_dir",
                    "pass",
                    format!("config_dir `{dir}` exists as a non-symlink directory"),
                    None,
                ));
            } else {
                checks.push(doctor_check(
                    "config_dir",
                    "fail",
                    "program.config.config_dir_invalid: config_dir must be an existing non-symlink directory",
                    Some("Create the configured config_dir outside any symlink or reparse point.".to_owned()),
                ));
            }
        }
        None => checks.push(doctor_check(
            "config_dir",
            "pass",
            "config_dir is not configured",
            None,
        )),
    }
    let mut isolation_warnings = Vec::new();
    if let Some(dir) = subject.config_dir.as_deref() {
        let dir_path = Path::new(dir);
        if let Ok(cwd) = std::env::current_dir() {
            let cwd = std::fs::canonicalize(&cwd).unwrap_or(cwd);
            let canonical_dir =
                std::fs::canonicalize(dir_path).unwrap_or_else(|_| dir_path.to_path_buf());
            if canonical_dir.starts_with(&cwd) {
                isolation_warnings
                    .push("config_dir is inside the current workspace root".to_owned());
            }
        }
        if dir_path.join("pending-action-links").exists() {
            isolation_warnings
                .push("config_dir contains a leftover pending-action-links directory".to_owned());
        }
    }
    if isolation_warnings.is_empty() {
        checks.push(doctor_check(
            "config_dir_isolation",
            "pass",
            "config_dir isolation checks passed",
            None,
        ));
    } else {
        checks.push(doctor_check(
            "config_dir_isolation",
            "warn",
            isolation_warnings.join("; "),
            Some("Consider moving config_dir outside the workspace and clearing stale pending-action-links.".to_owned()),
        ));
    }
    if !snapshot.diagnostics.is_empty() {
        checks.push(doctor_check(
            "secret_env",
            "warn",
            "credential check skipped until programs.toml passes validation",
            None,
        ));
    } else if subject.secret_env.is_empty() {
        checks.push(doctor_check(
            "secret_env",
            "pass",
            "no secret_env configured",
            None,
        ));
    } else {
        let mut unavailable = Vec::new();
        let mut backend_failed = Vec::new();
        for (_, secret_ref) in &subject.secret_env {
            match secret_probe.secret_available(secret_ref).await {
                Ok(true) => {}
                Ok(false) => unavailable.push(secret_ref.clone()),
                Err(_) => backend_failed.push(secret_ref.clone()),
            }
        }
        if !backend_failed.is_empty() {
            checks.push(doctor_check(
                "secret_env",
                "fail",
                format!(
                    "program.secret_unavailable: protected credential backend unavailable for {}",
                    backend_failed.join(", ")
                ),
                Some("Verify the protected credential backend is available, then rerun zen program doctor.".to_owned()),
            ));
        } else if !unavailable.is_empty() {
            checks.push(doctor_check(
                "secret_env",
                "fail",
                format!("program.secret_unavailable: {}", unavailable.join(", ")),
                Some("Configure the protected credential for the listed secret_ref values, then rerun zen program doctor.".to_owned()),
            ));
        } else {
            checks.push(doctor_check(
                "secret_env",
                "pass",
                format!(
                    "all {} secret_env references are available",
                    subject.secret_env.len()
                ),
                None,
            ));
        }
    }
    if let Some(schema_path) = schema_file {
        match validate_program_schema(toml_path, program_id, schema_path, true) {
            Ok(report) if report.ok => checks.push(doctor_check(
                "schema",
                "pass",
                "program subcommand classifications match the schema file",
                None,
            )),
            Ok(report) => checks.push(doctor_check(
                "schema",
                "fail",
                format!(
                    "PROGRAM_SCHEMA_VALIDATION_FAILED: missing_in_schema=[{}] conflicts=[{}] contract_issues=[{}]",
                    report.missing_in_schema.join(", "),
                    report
                        .classification_conflicts
                        .iter()
                        .map(|conflict| format!(
                            "{} configured={} schema_expected={}",
                            conflict.subcommand, conflict.configured, conflict.schema_expected
                        ))
                        .collect::<Vec<_>>()
                        .join(", "),
                    report.contract_issues.join(", "),
                ),
                Some("Reconcile programs.toml subcommand classifications with the schema file.".to_owned()),
            )),
            Err(error) => checks.push(doctor_check(
                "schema",
                "fail",
                format!(
                    "PROGRAM_SCHEMA_LOAD_FAILED: {}",
                    sanitize_toml_error_message(&error.to_string())
                ),
                Some("Verify the --schema-file path and JSON shape.".to_owned()),
            )),
        }
    }
    Ok(finish(checks))
}
