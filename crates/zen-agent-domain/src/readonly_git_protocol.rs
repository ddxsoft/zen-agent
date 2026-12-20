use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

pub const READONLY_GIT_QUERY_REVISION: &str = "v0.22.0-readonly-git-query-v1";
pub const READONLY_GIT_WIRE_LIMIT: usize = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadonlyGitDiffScope {
    WorkingTree,
    Staged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadonlyGitQueryWire {
    pub schema_revision: String,
    pub query_kind: crate::ReadonlyGitQueryKind,
    pub ref_name: Option<String>,
    pub pathspecs: Vec<String>,
    pub include_branch: bool,
    pub max_count: u32,
    pub scope: ReadonlyGitDiffScope,
    pub max_output_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadonlyGitQueryOutput {
    pub summary: crate::ReadonlyGitOutputSummary,
    pub output_text: String,
    pub original_bytes_exact: bool,
    pub filtered_path_count: u32,
}

impl ReadonlyGitQueryWire {
    pub fn validate(&self) -> Result<()> {
        use crate::ReadonlyGitQueryKind::*;
        ensure!(
            self.schema_revision == READONLY_GIT_QUERY_REVISION,
            "git.schema_unsupported"
        );
        ensure!(
            (1..=65_536).contains(&self.max_output_bytes),
            "git.output_budget_invalid"
        );
        ensure!((1..=100).contains(&self.max_count), "git.max_count_invalid");
        ensure!(self.pathspecs.len() <= 128, "git.pathspec_budget");
        if self.query_kind != Log {
            ensure!(self.max_count == 20, "git.field_not_applicable");
        }
        if self.query_kind != Diff {
            ensure!(
                self.scope == ReadonlyGitDiffScope::WorkingTree,
                "git.field_not_applicable"
            );
        }
        if self.query_kind != Status {
            ensure!(self.include_branch, "git.field_not_applicable");
        }
        match self.query_kind {
            Status => ensure!(
                self.ref_name.is_none() && self.pathspecs.is_empty(),
                "git.field_not_applicable"
            ),
            Log => ensure!(self.pathspecs.is_empty(), "git.field_not_applicable"),
            Diff => ensure!(self.ref_name.is_none(), "git.field_not_applicable"),
            Show => ensure!(
                self.ref_name.is_some() && self.pathspecs.len() <= 1,
                "git.show_invalid"
            ),
        }
        if let Some(reference) = &self.ref_name {
            validate_readonly_git_ref(reference)?;
        }
        for path in &self.pathspecs {
            validate_readonly_git_path(path)?;
        }
        Ok(())
    }
}

pub fn validate_readonly_git_ref(reference: &str) -> Result<()> {
    ensure!(
        !reference.is_empty() && reference.len() <= 1024,
        "git.ref_invalid"
    );
    ensure!(
        !reference.starts_with('-')
            && !reference.ends_with('/')
            && !reference.contains("..")
            && !reference.contains("//"),
        "git.ref_invalid"
    );
    ensure!(
        reference
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/')),
        "git.ref_invalid"
    );
    ensure!(
        !reference.starts_with("refs/")
            || reference.starts_with("refs/heads/")
            || reference.starts_with("refs/tags/"),
        "git.ref_invalid"
    );
    for component in reference.split('/') {
        ensure!(
            !component.is_empty()
                && !component.starts_with('.')
                && !component.ends_with('.')
                && !component.ends_with(".lock"),
            "git.ref_invalid"
        );
    }
    Ok(())
}

pub fn validate_readonly_git_path(path: &str) -> Result<()> {
    ensure!(
        !path.trim().is_empty() && path.len() <= 4096 && !path.starts_with('/'),
        "git.pathspec_invalid"
    );
    ensure!(
        !path
            .chars()
            .any(|c| c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '[' | ']')),
        "git.pathspec_invalid"
    );
    ensure!(!is_sensitive_workspace_path(path), "git.path_sensitive");
    let mut count = 0;
    for part in path.split('/') {
        count += 1;
        ensure!(
            !part.is_empty() && part != "." && part != ".." && !part.eq_ignore_ascii_case(".git"),
            "git.pathspec_invalid"
        );
        ensure!(!part.ends_with(['.', ' ']), "git.pathspec_invalid");
        let stem = part
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        ensure!(
            !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                && !(stem.len() == 4
                    && (stem.starts_with("COM") || stem.starts_with("LPT"))
                    && stem.as_bytes()[3].is_ascii_digit()),
            "git.pathspec_invalid"
        );
    }
    ensure!(count <= 128, "git.pathspec_invalid");
    Ok(())
}

/// Shared lexical sensitive-file rules; filesystem handles enforce identity separately.
pub fn is_sensitive_workspace_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    let mut parts: Vec<String> = Vec::new();
    for (idx, raw) in normalized.split('/').enumerate() {
        if raw.is_empty() || raw == "." {
            continue;
        }
        // Strip leading Windows drive prefix (e.g. `c:workbench.json`) before ADS split.
        let raw = if idx == 0
            && raw.len() > 2
            && raw.as_bytes()[0].is_ascii_alphabetic()
            && raw.as_bytes()[1] == b':'
        {
            &raw[2..]
        } else {
            raw
        };
        if raw == ".." {
            parts.pop();
            continue;
        }
        // Windows treats the first `:` as an alternate-data-stream separator
        // and strips trailing dots/spaces from path components; normalize both
        // so `.env `, `.env.`, `.env::$DATA` and `execpolicy.toml.` cannot hide.
        let stream_free = raw.split(':').next().unwrap_or(raw);
        let cleaned = stream_free.trim_end_matches(['.', ' ']);
        if cleaned.is_empty() {
            continue;
        }
        parts.push(cleaned.to_owned());
    }
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    if parts
        .iter()
        .any(|part| *part == ".ssh" || *part == ".env" || part.starts_with(".env."))
    {
        return true;
    }
    for (idx, part) in parts.iter().enumerate() {
        if *part != ".zen-agent" {
            continue;
        }
        let tail = &parts[idx + 1..];
        // v0.30.2: offloaded program output artifacts live under
        // `.zen-agent/runtime-outputs/` and are only readable through the
        // managed `native.program.output_read` tool. Generic workspace tools
        // must never expose one session's (or workspace's) artifacts to
        // another, so the entire subtree stays sensitive.
        if tail
            .first()
            .is_some_and(|next| matches!(*next, "runtime-outputs" | "runtime"))
        {
            return true;
        }
        if tail.first().is_some_and(|next| *next != "skills")
            && tail.iter().any(|comp| {
                comp.ends_with(".toml")
                    || *comp == "service.json"
                    || *comp == "secret.kek"
                    || comp.starts_with("state.sqlite3")
                    || comp.starts_with("secrets.")
            })
        {
            return true;
        }
    }
    parts.iter().next_back().is_some_and(|name| {
        matches!(
            *name,
            "id_rsa" | "id_ed25519" | "credentials" | "credentials.json" | "token" | "workbench.json"
        ) || name.starts_with("secrets.")
            || name.starts_with(".workbench.json.tmp.")
    })
}

pub fn decode_readonly_git_query(bytes: &[u8]) -> Result<ReadonlyGitQueryWire> {
    anyhow::ensure!(bytes.len() <= READONLY_GIT_WIRE_LIMIT, "git.input_budget");
    let wire: ReadonlyGitQueryWire = serde_json::from_slice(bytes)?;
    wire.validate()?;
    Ok(wire)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn execpolicy_config_is_sensitive_workspace_path() {
        assert!(is_sensitive_workspace_path(".zen-agent/execpolicy.toml"));
        assert!(is_sensitive_workspace_path("sub/.zen-agent/execpolicy.toml"));
        assert!(is_sensitive_workspace_path(".ZEN-AGENT\\execpolicy.toml"));
    }

    #[test]
    fn workbench_runtime_file_is_sensitive_workspace_path() {
        for path in [
            ".zen-agent/runtime/workbench.json",
            ".zen-agent/runtime/anything",
            "workbench.json",
            "workbench.json.",
            "workbench.json::$DATA",
            "sub/../workbench.json",
            "C:workbench.json",
            "C:.zen-agent\\runtime\\workbench.json",
            ".workbench.json.tmp.1234.deadbeef",
        ] {
            assert!(is_sensitive_workspace_path(path), "expected {path} to be sensitive");
        }
    }
}
