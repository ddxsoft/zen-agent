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
    let mut doc: toml::Table = raw.parse()?;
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
) -> Result<String> {
    let raw = match entry.get("path").or_else(|| entry.get("name")) {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| anyhow::anyhow!("schema command path array must contain strings"))
            })
            .collect::<Result<Vec<_>>>()?
            .join(" "),
        _ => anyhow::bail!("schema command entry missing string/array `path` or `name`"),
    };
    normalize_subcommand_key(&raw)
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
            _ => anyhow::bail!(
                "schema command `{command_name}` has invalid sideEffects field"
            ),
        }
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
    anyhow::ensure!(
        is_valid_program_id(program_id),
        "program_id `{program_id}` is invalid"
    );
    let toml_raw = read_regular_non_symlink_text(toml_path, "programs.toml")?;
    let doc: toml::Table = toml_raw.parse()?;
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
    anyhow::ensure!(!commands.is_empty(), "schema `commands` array must not be empty");

    let mut schema_map: BTreeMap<String, &'static str> = BTreeMap::new();
    for item in commands {
        let obj = item
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("schema command entry must be a JSON object"))?;
        let name = parse_schema_subcommand_path(obj)?;
        let expected = parse_schema_side_effect_class(obj, &name)?;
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
    let ok = missing_in_schema.is_empty() && classification_conflicts.is_empty();

    Ok(ProgramSchemaValidationReport {
        program_id: program_id.to_owned(),
        ok,
        missing_in_schema,
        extra_in_schema,
        classification_conflicts,
    })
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
            Ok(None) | Err(_) => Ok(false),
        }
    }
}

const DOCTOR_MANDATORY_DENIED_FLAGS: &[&str] = &[
    "--endpoint", "--actor", "--context", "--config-dir", "--token",
    "--allow-insecure", "--insecure", "--api-key", "--password",
];

#[derive(Debug, Clone)]
struct DoctorConfigEntry {
    executable: String,
    executable_sha256: String,
    config_dir: Option<String>,
    secret_env: Vec<(String, String)>,
}

type DoctorConfigError = (String, String);

fn doctor_config_error(code: &str, message: impl Into<String>) -> DoctorConfigError {
    (code.to_owned(), message.into())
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

fn is_sha256_digest_value(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

fn is_valid_cwd_relative(value: &str) -> bool {
    let bytes = value.as_bytes();
    let has_drive_prefix = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if value.is_empty()
        || value.len() > 256
        || value.trim() != value
        || value.chars().any(char::is_control)
        || value.contains('\\')
        || value.starts_with('/')
        || has_drive_prefix
        || Path::new(value).is_absolute()
    {
        return false;
    }
    !value.split('/').any(|segment| segment.is_empty() || segment == "..")
}

fn is_valid_env_name(value: &str) -> bool {
    if value.is_empty() || value.len() > 128 {
        return false;
    }
    let mut bytes = value.bytes();
    matches!(bytes.next(), Some(b'A'..=b'Z' | b'_'))
        && bytes.all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

fn is_sensitive_env_name(value: &str) -> bool {
    let upper = value.to_ascii_uppercase();
    upper.contains("TOKEN")
        || upper.contains("SECRET")
        || upper.contains("PASSWORD")
        || upper.contains("API_KEY")
        || upper.contains("CREDENTIAL")
        || upper.contains("PRIVATE")
        || upper.starts_with("AWS_")
        || upper.starts_with("OPENAI_")
        || upper.starts_with("ANTHROPIC_")
        || upper.starts_with("ZEN_AGENT_")
}

fn is_valid_secret_ref(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !value.contains("..")
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
        })
}

fn doctor_u64(table: &toml::Table, key: &str, default: u64, code: &str) -> Result<u64, DoctorConfigError> {
    match table.get(key) {
        None => Ok(default),
        Some(value) => value
            .as_integer()
            .filter(|raw| *raw >= 0)
            .map(|raw| raw as u64)
            .ok_or_else(|| doctor_config_error(code, format!("{key} must be a non-negative integer"))),
    }
}

fn validate_doctor_program_entry(
    program_id: &str,
    entry: &toml::Table,
) -> std::result::Result<DoctorConfigEntry, DoctorConfigError> {
    if !is_valid_program_id(program_id) {
        return Err(doctor_config_error(
            "program.config.id_invalid",
            "program id must match ^[a-z0-9_-]{1,64}$",
        ));
    }
    if let Some(display_name) = entry.get("display_name") {
        let name = display_name.as_str().ok_or_else(|| {
            doctor_config_error("program.config.id_invalid", "display_name must be a string")
        })?;
        if name.is_empty() || name.len() > 128 || name.trim() != name || name.chars().any(char::is_control) {
            return Err(doctor_config_error(
                "program.config.id_invalid",
                "display_name must be trimmed, control-free, and 1..=128 bytes",
            ));
        }
    }
    let executable = entry
        .get("executable")
        .and_then(toml::Value::as_str)
        .unwrap_or_default();
    if executable.is_empty() || executable.chars().any(char::is_control) || !Path::new(executable).is_absolute() {
        return Err(doctor_config_error(
            "program.config.executable_invalid",
            "executable must be a valid absolute path",
        ));
    }
    let executable_sha256 = entry
        .get("executable_sha256")
        .and_then(toml::Value::as_str)
        .unwrap_or_default();
    if !is_sha256_digest_value(executable_sha256) {
        return Err(doctor_config_error(
            "program.config.executable_digest_invalid",
            "executable_sha256 must use sha256:<64hex> format",
        ));
    }
    if let Some(cwd) = entry.get("cwd_relative") {
        let cwd = cwd.as_str().ok_or_else(|| {
            doctor_config_error("program.config.cwd_invalid", "cwd_relative must be a string")
        })?;
        if !is_valid_cwd_relative(cwd) {
            return Err(doctor_config_error(
                "program.config.cwd_invalid",
                "cwd_relative must be relative, forward-slash normalized, and contain no '..'",
            ));
        }
    }
    if let Some(origins) = entry.get("allowed_origins") {
        let origins = origins.as_array().ok_or_else(|| {
            doctor_config_error("program.config.origin_invalid", "allowed_origins must be an array")
        })?;
        if origins.is_empty() {
            return Err(doctor_config_error(
                "program.config.origin_invalid",
                "allowed_origins must include at least one allowed local origin",
            ));
        }
        for origin in origins {
            let origin = origin.as_str().ok_or_else(|| {
                doctor_config_error("program.config.origin_invalid", "allowed_origins entries must be strings")
            })?;
            if !matches!(origin, "local_interactive" | "acp") {
                return Err(doctor_config_error(
                    "program.config.origin_invalid",
                    "allowed_origins may only contain 'local_interactive' and 'acp'",
                ));
            }
        }
    }
    let timeout_secs = doctor_u64(entry, "timeout_secs", 120, "program.config.timeout_invalid")?;
    if !(1..=1800).contains(&timeout_secs) {
        return Err(doctor_config_error(
            "program.config.timeout_invalid",
            "timeout_secs must be within 1..=1800",
        ));
    }
    let max_output_bytes = doctor_u64(
        entry,
        "max_output_bytes",
        262_144,
        "program.config.output_limit_invalid",
    )?;
    if !(1024..=1_048_576).contains(&max_output_bytes) {
        return Err(doctor_config_error(
            "program.config.output_limit_invalid",
            "max_output_bytes is outside 1024..=1MiB",
        ));
    }
    let max_stdin_bytes = doctor_u64(
        entry,
        "max_stdin_bytes",
        65_536,
        "program.config.stdin_limit_invalid",
    )?;
    if max_stdin_bytes > 1_048_576 {
        return Err(doctor_config_error(
            "program.config.stdin_limit_invalid",
            "max_stdin_bytes exceeds 1MiB",
        ));
    }
    let max_file_size_bytes = doctor_u64(
        entry,
        "max_file_size_bytes",
        256 * 1024 * 1024,
        "program.config.file_size_limit_invalid",
    )?;
    if max_file_size_bytes < max_output_bytes || max_file_size_bytes > 2 * 1024 * 1024 * 1024 {
        return Err(doctor_config_error(
            "program.config.file_size_limit_invalid",
            "max_file_size_bytes must be within max_output_bytes..=2GiB",
        ));
    }
    let config_dir = match entry.get("config_dir") {
        None => None,
        Some(value) => {
            let dir = value.as_str().ok_or_else(|| {
                doctor_config_error("program.config.config_dir_invalid", "config_dir must be a string path")
            })?;
            if dir.is_empty() || dir.trim() != dir || dir.chars().any(char::is_control) || !Path::new(dir).is_absolute() {
                return Err(doctor_config_error(
                    "program.config.config_dir_invalid",
                    "config_dir must be a trimmed absolute path",
                ));
            }
            let dir_meta = std::fs::symlink_metadata(dir).map_err(|_| {
                doctor_config_error("program.config.config_dir_invalid", "config_dir does not exist")
            })?;
            if is_symlink_or_reparse(&dir_meta) || !dir_meta.is_dir() {
                return Err(doctor_config_error(
                    "program.config.config_dir_invalid",
                    "config_dir must be an existing non-symlink directory",
                ));
            }
            std::fs::canonicalize(dir).map_err(|_| {
                doctor_config_error("program.config.config_dir_invalid", "config_dir cannot be canonicalized")
            })?;
            Some(dir.to_owned())
        }
    };
    if let Some(prepend_args) = entry.get("prepend_args") {
        let args = prepend_args.as_array().ok_or_else(|| {
            doctor_config_error("program.config.prepend_args_invalid", "prepend_args must be an array")
        })?;
        if args.len() > 16 {
            return Err(doctor_config_error(
                "program.config.prepend_args_invalid",
                "prepend_args exceeds 16 items",
            ));
        }
        for arg in args {
            let arg = arg.as_str().ok_or_else(|| {
                doctor_config_error("program.config.prepend_args_invalid", "prepend_args entries must be strings")
            })?;
            if arg.is_empty() || arg.len() > 256 || arg.chars().any(char::is_control) {
                return Err(doctor_config_error(
                    "program.config.prepend_args_invalid",
                    "prepend_args item must be control-free and 1..=256 bytes",
                ));
            }
        }
    }
    let denied_flags = entry
        .get("denied_flags")
        .and_then(toml::Value::as_array)
        .ok_or_else(|| {
            doctor_config_error(
                "program.config.denied_flags_incomplete",
                "denied_flags must be declared",
            )
        })?;
    let mut denied_flag_names = Vec::new();
    for flag in denied_flags {
        let flag = flag.as_str().ok_or_else(|| {
            doctor_config_error(
                "program.config.denied_flags_incomplete",
                "denied_flags entries must be strings",
            )
        })?;
        if flag.is_empty()
            || flag.len() > 128
            || flag.trim() != flag
            || flag.chars().any(char::is_control)
            || flag.contains('=')
        {
            return Err(doctor_config_error(
                "program.config.denied_flags_incomplete",
                "denied_flags entries must be trimmed, control-free flag names",
            ));
        }
        denied_flag_names.push(flag);
    }
    for mandatory in DOCTOR_MANDATORY_DENIED_FLAGS {
        if !denied_flag_names.iter().any(|flag| flag == mandatory) {
            return Err(doctor_config_error(
                "program.config.denied_flags_incomplete",
                format!("denied_flags is missing mandatory flag {mandatory}"),
            ));
        }
    }
    let mut env_names = std::collections::BTreeSet::new();
    if let Some(allowlist) = entry.get("pass_env_allowlist") {
        let allowlist = allowlist.as_array().ok_or_else(|| {
            doctor_config_error("program.config.pass_env_invalid", "pass_env_allowlist must be an array")
        })?;
        for name in allowlist {
            let name = name.as_str().ok_or_else(|| {
                doctor_config_error("program.config.pass_env_invalid", "pass_env_allowlist entries must be strings")
            })?;
            if !is_valid_env_name(name) || is_sensitive_env_name(name) {
                return Err(doctor_config_error(
                    "program.config.pass_env_invalid",
                    "pass_env_allowlist contains an invalid or sensitive environment variable name",
                ));
            }
            if !env_names.insert(name.to_owned()) {
                return Err(doctor_config_error(
                    "program.config.pass_env_invalid",
                    "duplicate entry in pass_env_allowlist",
                ));
            }
        }
    }
    if let Some(env) = entry.get("env") {
        let env = env.as_table().ok_or_else(|| {
            doctor_config_error("program.config.env_name_invalid", "env must be a table")
        })?;
        for (name, raw_value) in env {
            if !is_valid_env_name(name) || is_sensitive_env_name(name) {
                return Err(doctor_config_error(
                    "program.config.env_name_invalid",
                    "env contains an invalid or sensitive environment variable name",
                ));
            }
            if env_names.contains(name) {
                return Err(doctor_config_error(
                    "program.config.env_conflict",
                    "environment variable cannot appear in both env and pass_env_allowlist",
                ));
            }
            let value = raw_value.as_str().ok_or_else(|| {
                doctor_config_error("program.config.env_value_invalid", "env values must be strings")
            })?;
            if value.contains("{config_dir}") && config_dir.is_none() {
                return Err(doctor_config_error(
                    "program.config.config_dir_invalid",
                    "env uses {config_dir} placeholder without config_dir configured",
                ));
            }
            if value.len() > 4096 || value.chars().any(char::is_control) {
                return Err(doctor_config_error(
                    "program.config.env_value_invalid",
                    "env value must be control-free and <= 4096 bytes",
                ));
            }
            env_names.insert(name.clone());
        }
    }
    let mut secret_env = Vec::new();
    if let Some(table) = entry.get("secret_env") {
        let table = table.as_table().ok_or_else(|| {
            doctor_config_error("program.config.secret_ref_invalid", "secret_env must be a table")
        })?;
        for (name, raw_ref) in table {
            let secret_ref = raw_ref.as_str().ok_or_else(|| {
                doctor_config_error("program.config.secret_ref_invalid", "secret_env values must be strings")
            })?;
            if !is_valid_env_name(name) || !is_valid_secret_ref(secret_ref) {
                return Err(doctor_config_error(
                    "program.config.secret_ref_invalid",
                    "secret_env requires a valid env var name and [a-z0-9._-]{1,128} secret_ref",
                ));
            }
            if !env_names.insert(name.clone()) {
                return Err(doctor_config_error(
                    "program.config.env_conflict",
                    "secret_env variable conflicts with env or pass_env_allowlist",
                ));
            }
            secret_env.push((name.clone(), secret_ref.to_owned()));
        }
    }
    let subcommands = entry
        .get("subcommands")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| {
            doctor_config_error("program.config.subcommand_invalid", "at least one subcommand must be declared")
        })?;
    if subcommands.is_empty() {
        return Err(doctor_config_error(
            "program.config.subcommand_invalid",
            "at least one subcommand must be declared",
        ));
    }
    let mut normalized_classes = BTreeMap::<String, String>::new();
    for (raw_sub, raw_class) in subcommands {
        let normalized = normalize_subcommand_key(raw_sub).ok_or_else(|| {
            doctor_config_error(
                "program.config.subcommand_invalid",
                "subcommand key must be non-empty non-flag tokens",
            )
        })?;
        if normalized_classes.contains_key(&normalized) {
            return Err(doctor_config_error(
                "program.config.subcommand_duplicate",
                "duplicate subcommand after whitespace normalization",
            ));
        }
        let class = raw_class.as_str().ok_or_else(|| {
            doctor_config_error(
                "program.config.subcommand_invalid",
                "subcommand classification must be 'read' or 'write'",
            )
        })?;
        if !matches!(class, "read" | "write") {
            return Err(doctor_config_error(
                "program.config.subcommand_invalid",
                "subcommand classification must be 'read' or 'write'",
            ));
        }
        normalized_classes.insert(normalized, class.to_owned());
    }
    if let Some(reconcile) = entry.get("reconcile_subcommand") {
        let raw = reconcile.as_str().ok_or_else(|| {
            doctor_config_error("program.config.recovery_subcommand_invalid", "reconcile_subcommand must be a string")
        })?;
        let normalized = normalize_subcommand_key(raw).ok_or_else(|| {
            doctor_config_error(
                "program.config.recovery_subcommand_invalid",
                "reconcile_subcommand must be non-empty non-flag tokens",
            )
        })?;
        match normalized_classes.get(&normalized).map(String::as_str) {
            Some("read") => {}
            _ => {
                return Err(doctor_config_error(
                    "program.config.recovery_subcommand_invalid",
                    "reconcile_subcommand must reference a registered 'read' subcommand",
                ));
            }
        }
    }
    if let Some(recovery) = entry.get("recovery_subcommands") {
        let recovery = recovery.as_array().ok_or_else(|| {
            doctor_config_error("program.config.recovery_subcommand_invalid", "recovery_subcommands must be an array")
        })?;
        if recovery.len() > 16 {
            return Err(doctor_config_error(
                "program.config.recovery_subcommand_invalid",
                "recovery_subcommands must declare at most 16 entries",
            ));
        }
        for raw in recovery {
            let raw = raw.as_str().ok_or_else(|| {
                doctor_config_error("program.config.recovery_subcommand_invalid", "recovery_subcommands entries must be strings")
            })?;
            let normalized = normalize_subcommand_key(raw).ok_or_else(|| {
                doctor_config_error(
                    "program.config.recovery_subcommand_invalid",
                    "recovery_subcommands entries must be non-empty non-flag tokens",
                )
            })?;
            if !normalized_classes.contains_key(&normalized) {
                return Err(doctor_config_error(
                    "program.config.recovery_subcommand_invalid",
                    "recovery_subcommands entries must reference registered subcommands",
                ));
            }
        }
    }
    let async_allowed = match entry.get("async_allowed") {
        None => false,
        Some(value) => value.as_bool().ok_or_else(|| {
            doctor_config_error("program.config.async_wait_invalid", "async_allowed must be a boolean")
        })?,
    };
    if entry.get("default_wait_secs").is_some() {
        let wait_secs = doctor_u64(entry, "default_wait_secs", 0, "program.config.async_wait_invalid")?;
        if !async_allowed || wait_secs == 0 || wait_secs > timeout_secs {
            return Err(doctor_config_error(
                "program.config.async_wait_invalid",
                "default_wait_secs requires async_allowed = true and 1..=timeout_secs",
            ));
        }
    }
    if let Some(contract) = entry.get("contract") {
        let contract = contract.as_table().ok_or_else(|| {
            doctor_config_error("program.config.contract_invalid", "contract must be a table")
        })?;
        let envelope_mode = contract
            .get("envelope_mode")
            .and_then(toml::Value::as_str)
            .unwrap_or("raw");
        if !matches!(envelope_mode, "raw" | "json_envelope") {
            return Err(doctor_config_error(
                "program.config.contract_invalid",
                "contract.envelope_mode must be 'raw' or 'json_envelope'",
            ));
        }
        for key in [
            "schema_version_pointer",
            "status_pointer",
            "data_pointer",
            "blocker_pointer",
            "error_pointer",
            "next_actions_pointer",
        ] {
            if let Some(pointer) = contract.get(key) {
                let pointer = pointer.as_str().ok_or_else(|| {
                    doctor_config_error("program.config.contract_invalid", format!("{key} must be a string"))
                })?;
                if !pointer.starts_with('/') || pointer.len() > 256 || pointer.chars().any(char::is_control) {
                    return Err(doctor_config_error(
                        "program.config.contract_invalid",
                        format!("{key} must be a control-free JSON Pointer starting with '/'"),
                    ));
                }
            }
        }
        if contract.get("expected_schema_prefix").is_some()
            && contract.get("expected_schema_version").is_some()
        {
            return Err(doctor_config_error(
                "program.config.contract_invalid",
                "configure only one of expected_schema_version and expected_schema_prefix",
            ));
        }
        if (contract.get("expected_schema_prefix").is_some()
            || contract.get("expected_schema_version").is_some())
            && contract.get("schema_version_pointer").is_none()
        {
            return Err(doctor_config_error(
                "program.config.contract_invalid",
                "an expected contract schema requires contract.schema_version_pointer",
            ));
        }
    }
    Ok(DoctorConfigEntry {
        executable: executable.to_owned(),
        executable_sha256: executable_sha256.to_owned(),
        config_dir,
        secret_env,
    })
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
    let raw = match read_regular_non_symlink_text(toml_path, "programs.toml") {
        Ok(raw) => raw,
        Err(error) => {
            checks.push(doctor_check(
                "config",
                "fail",
                format!("program.config.parse_error: {error}"),
                Some("Ensure <profile>/programs.toml is a regular non-symlink file within 1 MiB.".to_owned()),
            ));
            return Ok(finish(checks));
        }
    };
    let doc: toml::Table = match raw.parse() {
        Ok(doc) => doc,
        Err(error) => {
            checks.push(doctor_check(
                "config",
                "fail",
                format!("program.config.parse_error: invalid programs.toml syntax: {error}"),
                Some("Fix programs.toml TOML syntax and unknown fields, then rerun zen program doctor.".to_owned()),
            ));
            return Ok(finish(checks));
        }
    };
    let entry = doc
        .get("programs")
        .and_then(toml::Value::as_table)
        .and_then(|programs| programs.get(program_id))
        .and_then(toml::Value::as_table);
    let Some(entry) = entry else {
        checks.push(doctor_check(
            "config",
            "fail",
            format!("program.config.program_missing: program `{program_id}` is not registered"),
            Some(format!("Declare [programs.{program_id}] in programs.toml.")),
        ));
        return Ok(finish(checks));
    };
    let validated = match validate_doctor_program_entry(program_id, entry) {
        Ok(validated) => {
            checks.push(doctor_check(
                "config",
                "pass",
                "programs.toml parsed and target program configuration is valid",
                None,
            ));
            validated
        }
        Err((code, message)) => {
            checks.push(doctor_check(
                "config",
                "fail",
                format!("{code}: {message}"),
                Some("Fix the reported programs.toml validation error, then rerun zen program doctor.".to_owned()),
            ));
            return Ok(finish(checks));
        }
    };
    let exe_path = Path::new(&validated.executable);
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
                Some("Point executable at the real binary file (no symlink or reparse point).".to_owned()),
            ));
            false
        }
        Err(error) => {
            checks.push(doctor_check(
                "executable_path",
                "fail",
                format!("program.config.executable_invalid: executable is unreadable: {error}"),
                Some("Install the executable at the configured path, then rerun zen program doctor.".to_owned()),
            ));
            false
        }
    };
    if exe_ready {
        match sha256_file_digest_string(exe_path) {
            Ok(actual) if actual == validated.executable_sha256 => checks.push(doctor_check(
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
    match validated.config_dir.as_deref() {
        Some(dir) => checks.push(doctor_check(
            "config_dir",
            "pass",
            format!("config_dir `{dir}` exists as a non-symlink directory"),
            None,
        )),
        None => checks.push(doctor_check(
            "config_dir",
            "pass",
            "config_dir is not configured",
            None,
        )),
    }
    let mut isolation_warnings = Vec::new();
    if let Some(dir) = validated.config_dir.as_deref() {
        let dir_path = Path::new(dir);
        if let Ok(cwd) = std::env::current_dir() {
            let cwd = std::fs::canonicalize(&cwd).unwrap_or(cwd);
            let canonical_dir =
                std::fs::canonicalize(dir_path).unwrap_or_else(|_| dir_path.to_path_buf());
            if canonical_dir.starts_with(&cwd) {
                isolation_warnings.push("config_dir is inside the current workspace root".to_owned());
            }
        }
        if dir_path.join("pending-action-links").exists() {
            isolation_warnings.push(
                "config_dir contains a leftover pending-action-links directory".to_owned(),
            );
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
    if validated.secret_env.is_empty() {
        checks.push(doctor_check(
            "secret_env",
            "pass",
            "no secret_env configured",
            None,
        ));
    } else {
        let mut unavailable = Vec::new();
        for (_, secret_ref) in &validated.secret_env {
            let available = matches!(secret_probe.secret_available(secret_ref).await, Ok(true));
            if !available {
                unavailable.push(secret_ref.clone());
            }
        }
        if unavailable.is_empty() {
            checks.push(doctor_check(
                "secret_env",
                "pass",
                format!(
                    "all {} secret_env references are available",
                    validated.secret_env.len()
                ),
                None,
            ));
        } else {
            checks.push(doctor_check(
                "secret_env",
                "fail",
                format!("program.secret_unavailable: {}", unavailable.join(", ")),
                Some("Configure the protected credential for the listed secret_ref values, then rerun zen program doctor.".to_owned()),
            ));
        }
    }
    if let Some(schema_path) = schema_file {
        match validate_program_against_schema(toml_path, program_id, schema_path) {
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
                    "PROGRAM_SCHEMA_VALIDATION_FAILED: missing_in_schema=[{}] conflicts=[{}]",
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
                ),
                Some("Reconcile programs.toml subcommand classifications with the schema file.".to_owned()),
            )),
            Err(error) => checks.push(doctor_check(
                "schema",
                "fail",
                format!("PROGRAM_SCHEMA_LOAD_FAILED: {error}"),
                Some("Verify the --schema-file path and JSON shape.".to_owned()),
            )),
        }
    }
    Ok(finish(checks))
}
