//! Fail-closed `<profile>/execpolicy.toml` loader (v0.31.0).
//!
//! A missing file keeps the builtin read-only policy enabled. Any unreadable,
//! oversized, linked, syntactically invalid, unknown-field, or unsafe config
//! degrades the ENTIRE policy to disabled (every shell command becomes
//! once-only) and surfaces a stable diagnostic code without echoing the file.

use std::collections::BTreeSet;
use std::fs::{self};
use std::io::Read;
use std::path::Path;

use serde::Deserialize;
use zen_agent_domain::{
    ExecPolicy, ReadOnlyRule, SecurityDigest, EXECPOLICY_SCHEMA_REVISION,
};

/// File name looked up under the profile directory.
pub const EXECPOLICY_FILE_NAME: &str = "execpolicy.toml";
const MAX_EXECPOLICY_TOML_BYTES: u64 = 64 * 1024;
const MAX_CUSTOM_RULES: usize = 64;
const MAX_DISABLED_FAMILIES: usize = 8;
const MAX_PREFIX_TOKENS: usize = 16;
const MAX_PREFIX_TOKEN_BYTES: usize = 256;
const MAX_DENIED_FLAGS: usize = 32;
const MAX_DENIED_FLAG_BYTES: usize = 128;

const BUILTIN_FAMILIES: [&str; 4] = [
    "git_read",
    "fs_inspect",
    "build_inspect",
    "version_probe",
];

const FORBIDDEN_INTERPRETERS: &[&str] = &[
    "sh", "bash", "zsh", "dash", "ksh", "fish", "cmd", "powershell", "pwsh", "python",
    "python3", "py", "node", "deno", "bun", "perl", "ruby", "php", "lua", "wscript", "cscript",
    "mshta", "eval", "exec", "env", "xargs", "busybox", "sed", "awk",
];

const FORBIDDEN_INTERPRETER_PREFIXES: &[&str] = &[
    "python", "node", "ruby", "perl", "php", "lua", "pwsh", "powershell",
];

#[derive(Debug, Clone)]
pub struct LoadedExecPolicy {
    pub policy: ExecPolicy,
    pub digest: SecurityDigest,
    pub diagnostic: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecPolicyFile {
    schema_version: u32,
    #[serde(default = "default_enabled")]
    enabled: bool,
    #[serde(default)]
    disabled_families: Vec<String>,
    #[serde(default)]
    custom_rules: Vec<CustomRuleFile>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CustomRuleFile {
    family: String,
    executable: String,
    subcommand_prefix: Vec<String>,
    #[serde(default)]
    denied_flags: Vec<String>,
}

fn default_enabled() -> bool {
    true
}

/// Loads `<profile_dir>/execpolicy.toml` fail-closed.
pub fn load_execpolicy(profile_dir: &Path) -> LoadedExecPolicy {
    let path = profile_dir.join(EXECPOLICY_FILE_NAME);
    match read_execpolicy_source(&path) {
        Ok(None) => builtin_default(),
        Err(code) => fail_closed(code),
        Ok(Some(source)) => match parse_and_build(&source) {
            Ok(policy) => {
                let digest = policy.digest();
                LoadedExecPolicy {
                    policy,
                    digest,
                    diagnostic: None,
                }
            }
            Err(code) => fail_closed(code),
        },
    }
}

fn builtin_default() -> LoadedExecPolicy {
    let policy = ExecPolicy::builtin();
    let digest = policy.digest();
    LoadedExecPolicy {
        policy,
        digest,
        diagnostic: None,
    }
}

fn fail_closed(code: &'static str) -> LoadedExecPolicy {
    let policy = ExecPolicy::disabled();
    let digest = policy.digest();
    LoadedExecPolicy {
        policy,
        digest,
        diagnostic: Some(code.to_owned()),
    }
}

fn read_execpolicy_source(path: &Path) -> Result<Option<String>, &'static str> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("execpolicy.config_unreadable"),
    };
    if crate::is_symlink_or_reparse_metadata(&metadata) || !metadata.is_file() {
        return Err("execpolicy.config_link_rejected");
    }
    if metadata.len() > MAX_EXECPOLICY_TOML_BYTES {
        return Err("execpolicy.config_too_large");
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path).map_err(|_| "execpolicy.config_unreadable")?;
    let opened = file.metadata().map_err(|_| "execpolicy.config_unreadable")?;
    if crate::is_symlink_or_reparse_metadata(&opened) || !opened.is_file() {
        return Err("execpolicy.config_link_rejected");
    }
    if opened.len() > MAX_EXECPOLICY_TOML_BYTES {
        return Err("execpolicy.config_too_large");
    }
    let mut bytes = Vec::new();
    file.take(MAX_EXECPOLICY_TOML_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "execpolicy.config_unreadable")?;
    if bytes.len() as u64 > MAX_EXECPOLICY_TOML_BYTES {
        return Err("execpolicy.config_too_large");
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| "execpolicy.config_invalid")
}

fn parse_and_build(source: &str) -> Result<ExecPolicy, &'static str> {
    let file: ExecPolicyFile = toml::from_str(source).map_err(|_| "execpolicy.config_invalid")?;
    if file.schema_version != EXECPOLICY_SCHEMA_REVISION {
        return Err("execpolicy.config_schema_unsupported");
    }
    if !file.enabled {
        return Ok(ExecPolicy::disabled());
    }
    if file.disabled_families.len() > MAX_DISABLED_FAMILIES {
        return Err("execpolicy.config_invalid");
    }
    let mut disabled = BTreeSet::new();
    for family in &file.disabled_families {
        if !BUILTIN_FAMILIES.contains(&family.as_str()) {
            return Err("execpolicy.config_unknown_family");
        }
        if !disabled.insert(family.clone()) {
            return Err("execpolicy.config_duplicate_family");
        }
    }
    let mut policy = ExecPolicy::builtin();
    policy
        .rules
        .retain(|rule| !disabled.contains(&rule.family));

    if file.custom_rules.len() > MAX_CUSTOM_RULES {
        return Err("execpolicy.config_invalid");
    }
    let mut families: BTreeSet<String> = BUILTIN_FAMILIES
        .iter()
        .map(|family| (*family).to_owned())
        .collect();
    for custom in &file.custom_rules {
        let family = custom.family.as_str();
        if !(1..=48).contains(&family.len())
            || !family
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        {
            return Err("execpolicy.config_bad_family");
        }
        if !families.insert(family.to_owned()) {
            return Err("execpolicy.config_duplicate_family");
        }
        let executable = normalize_custom_executable(&custom.executable)?;
        let prefix = validate_prefix(&custom.subcommand_prefix)?;
        let denied_flags = validate_denied_flags(&custom.denied_flags)?;
        policy.rules.push(ReadOnlyRule {
            family: family.to_owned(),
            executable,
            subcommand_prefixes: vec![prefix],
            denied_flags,
            version_only: false,
        });
    }
    Ok(policy)
}

fn normalize_custom_executable(raw: &str) -> Result<String, &'static str> {
    if raw.is_empty()
        || raw.len() > 64
        || raw.chars().any(|character| character.is_control() || character.is_whitespace())
    {
        return Err("execpolicy.config_bad_executable");
    }
    if !raw
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err("execpolicy.config_bad_executable");
    }
    let lowered = raw.to_ascii_lowercase();
    let normalized = lowered.strip_suffix(".exe").unwrap_or(&lowered).to_owned();
    if normalized.is_empty() || normalized == "." || normalized == ".." {
        return Err("execpolicy.config_bad_executable");
    }
    // Reserve retired operations even when the corresponding family is
    // disabled. Windows also resolves batch scripts and COM executables.
    const RESERVED: &[&str] = &[
        "ls", "wc", "head", "cat", "type", "findstr", "stat", "tree", "which", "where",
        "tail", "rg", "dir", "npm", "pnpm",
    ];
    let basename = [".bat", ".cmd", ".com"]
        .iter()
        .find_map(|suffix| normalized.strip_suffix(suffix))
        .unwrap_or(&normalized);
    if RESERVED.contains(&basename)
        || ExecPolicy::builtin().rules.iter().any(|rule| rule.executable == basename)
    {
        return Err("execpolicy.config_reserved_executable");
    }
    if is_forbidden_interpreter(basename) {
        return Err("execpolicy.config_interpreter_forbidden");
    }
    Ok(normalized)
}

fn is_forbidden_interpreter(name: &str) -> bool {
    FORBIDDEN_INTERPRETERS.contains(&name)
        || FORBIDDEN_INTERPRETER_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

fn validate_prefix(prefix: &[String]) -> Result<Vec<String>, &'static str> {
    if prefix.is_empty() {
        return Err("execpolicy.config_empty_prefix");
    }
    if prefix.len() > MAX_PREFIX_TOKENS {
        return Err("execpolicy.config_bad_token");
    }
    let mut tokens = Vec::with_capacity(prefix.len());
    for token in prefix {
        if token.is_empty()
            || token.len() > MAX_PREFIX_TOKEN_BYTES
            || token
                .chars()
                .any(|character| character.is_control() || character.is_ascii_whitespace())
            || token.contains(['"', '\''])
        {
            return Err("execpolicy.config_bad_token");
        }
        tokens.push(token.clone());
    }
    Ok(tokens)
}

fn validate_denied_flags(flags: &[String]) -> Result<Vec<String>, &'static str> {
    if flags.len() > MAX_DENIED_FLAGS {
        return Err("execpolicy.config_bad_token");
    }
    let mut out = Vec::with_capacity(flags.len());
    for flag in flags {
        if flag.is_empty()
            || flag.len() > MAX_DENIED_FLAG_BYTES
            || flag
                .chars()
                .any(|character| character.is_control() || character.is_ascii_whitespace())
            || flag.contains(['"', '\''])
        {
            return Err("execpolicy.config_bad_token");
        }
        out.push(flag.clone());
    }
    Ok(out)
}
