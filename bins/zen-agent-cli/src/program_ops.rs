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
