//! Static, zero-metacharacter read-only shell command classification.
//!
//! Pure and platform independent: the SAME decision is made for POSIX `sh -c`
//! and Windows `cmd.exe /C`, because any character with special meaning in
//! either shell makes the command opaque. Everything not provably read-only is
//! `Opaque` and keeps the once-only approval path.

use serde_json::json;
use sha2::{Digest, Sha256};

use crate::{is_sensitive_workspace_path, SecurityDigest};

pub const EXECPOLICY_SCHEMA_REVISION: u32 = 1;

/// Characters that are meaningful in POSIX sh or cmd.exe, plus glob characters
/// (a glob like `.e*` can expand to a sensitive file the token check never saw).
const FORBIDDEN: &[char] = &[
    ';', '&', '|', '>', '<', '`', '$', '%', '!', '^', '(', ')', '{', '}', '~', '\\', '*', '?', '[',
    ']', '\0', '\n', '\r',
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOnlyMatch {
    pub family: String,
    pub executable: String,
    pub argv: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecPolicyDecision {
    ReadOnly(ReadOnlyMatch),
    /// Stable reason code; the command keeps `OpaqueShell` + `ApproveOnce`.
    Opaque(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOnlyRule {
    pub family: String,
    pub executable: String,
    /// Exact argument lists. An empty list permits only a bare executable.
    pub subcommand_prefixes: Vec<Vec<String>>,
    pub denied_flags: Vec<String>,
    /// When true only `--version`/`-V`/`-version` (a single token) is accepted.
    pub version_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecPolicy {
    pub enabled: bool,
    pub rules: Vec<ReadOnlyRule>,
}

impl ExecPolicy {
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            rules: Vec::new(),
        }
    }

    pub fn builtin() -> Self {
        let rules = vec![
            rule(
                "git_read",
                "git",
                &[
                    &["rev-parse", "HEAD"],
                    &["rev-parse", "--abbrev-ref", "HEAD"],
                    &["rev-parse", "--show-toplevel"],
                    &["rev-parse", "--is-inside-work-tree"],
                ],
                &["-c", "-C", "--config-env", "--git-dir", "--work-tree"],
            ),
            rule("fs_inspect", "pwd", &[], &[]),
            version_rule("git"),
            version_rule("cargo"),
            version_rule("rustc"),
            version_rule("node"),
            version_rule("python"),
            version_rule("python3"),
            version_rule("pwsh"),
            version_rule("ffmpeg"),
            version_rule("ffprobe"),
        ];
        Self {
            enabled: true,
            rules,
        }
    }

    pub fn evaluate(&self, command: &str) -> ExecPolicyDecision {
        if !self.enabled {
            return ExecPolicyDecision::Opaque("policy_disabled");
        }
        if command
            .chars()
            .any(|character| FORBIDDEN.contains(&character) || character.is_control())
        {
            return ExecPolicyDecision::Opaque("metacharacter_present");
        }
        let tokens = match tokenize(command) {
            Ok(tokens) => tokens,
            Err(reason) => return ExecPolicyDecision::Opaque(reason),
        };
        let Some((first, rest)) = tokens.split_first() else {
            return ExecPolicyDecision::Opaque("empty_command");
        };
        if first.contains('=') {
            return ExecPolicyDecision::Opaque("metacharacter_present");
        }
        let exe = first.to_ascii_lowercase();
        let exe = exe.strip_suffix(".exe").unwrap_or(&exe).to_owned();
        if exe.contains('/') {
            return ExecPolicyDecision::Opaque("no_matching_rule");
        }
        let mut matched: Option<&ReadOnlyRule> = None;
        let mut denied = false;
        for rule in self.rules.iter().filter(|rule| rule.executable == exe) {
            match rule.check(rest) {
                RuleCheck::Match => {
                    if let Some(previous) = matched {
                        if previous.family != rule.family {
                            return ExecPolicyDecision::Opaque("ambiguous_rule");
                        }
                    } else {
                        matched = Some(rule);
                    }
                }
                RuleCheck::Denied => denied = true,
                RuleCheck::NoMatch => {}
            }
        }
        if denied {
            return ExecPolicyDecision::Opaque("denied_flag");
        }
        if rest.iter().any(|token| token_is_sensitive(token)) {
            return ExecPolicyDecision::Opaque("sensitive_path_argument");
        }
        let Some(rule) = matched else {
            return ExecPolicyDecision::Opaque("no_matching_rule");
        };
        ExecPolicyDecision::ReadOnly(ReadOnlyMatch {
            family: rule.family.clone(),
            executable: exe,
            argv: tokens.clone(),
        })
    }

    pub fn digest(&self) -> SecurityDigest {
        let mut rules: Vec<serde_json::Value> = self
            .rules
            .iter()
            .map(|rule| {
                let mut prefixes = rule.subcommand_prefixes.clone();
                prefixes.sort();
                let mut denied = rule.denied_flags.clone();
                denied.sort();
                json!({
                    "family": rule.family,
                    "executable": rule.executable,
                    "subcommand_prefixes": prefixes,
                    "denied_flags": denied,
                    "version_only": rule.version_only,
                })
            })
            .collect();
        rules.sort_by_key(|value| value.to_string());
        let payload = json!({
            "enabled": self.enabled,
            "rules": rules,
        })
        .to_string();
        let mut hasher = Sha256::new();
        hasher.update(b"zen-agent/execpolicy/v2");
        hasher.update([0]);
        hasher.update(payload.as_bytes());
        SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
            .expect("sha256 digest encodes")
    }
}

fn rule(
    family: &str,
    executable: &str,
    prefixes: &[&[&str]],
    denied_flags: &[&str],
) -> ReadOnlyRule {
    ReadOnlyRule {
        family: family.to_owned(),
        executable: executable.to_owned(),
        subcommand_prefixes: prefixes
            .iter()
            .map(|prefix| prefix.iter().map(|token| (*token).to_owned()).collect())
            .collect(),
        denied_flags: denied_flags.iter().map(|flag| (*flag).to_owned()).collect(),
        version_only: false,
    }
}

fn version_rule(executable: &str) -> ReadOnlyRule {
    ReadOnlyRule {
        family: "version_probe".to_owned(),
        executable: executable.to_owned(),
        subcommand_prefixes: Vec::new(),
        denied_flags: Vec::new(),
        version_only: true,
    }
}

enum RuleCheck {
    Match,
    Denied,
    NoMatch,
}

impl ReadOnlyRule {
    fn check(&self, rest: &[String]) -> RuleCheck {
        if self.version_only {
            return if rest.len() == 1 && matches!(rest[0].as_str(), "--version" | "-V" | "-version")
            {
                RuleCheck::Match
            } else {
                RuleCheck::NoMatch
            };
        }
        if rest
            .iter()
            .any(|token| flag_denied(token, &self.denied_flags))
        {
            return RuleCheck::Denied;
        }
        if (self.subcommand_prefixes.is_empty() && rest.is_empty())
            || self.subcommand_prefixes.iter().any(|args| args == rest)
        {
            RuleCheck::Match
        } else {
            RuleCheck::NoMatch
        }
    }
}

fn flag_denied(token: &str, denied: &[String]) -> bool {
    let token_lower = token.to_ascii_lowercase();
    if token.starts_with("--") {
        let name = token.split_once('=').map(|(name, _)| name).unwrap_or(token);
        return denied.iter().any(|flag| {
            if !flag.starts_with("--") {
                return false;
            }
            if name == flag {
                return true;
            }
            if name
                .strip_prefix(flag.as_str())
                .is_some_and(|tail| tail.starts_with('-'))
            {
                return true;
            }
            // GNU getopt_long accepts unique prefixes of long options.
            name.len() >= 3 && flag.starts_with(name)
        });
    }
    if token.starts_with('-') && token.len() > 1 {
        // Short options can be clustered or carry attached values (`-qf`,
        // `-cfoo`, `-nz`); any denied short letter in the cluster matches.
        let cluster = &token[1..];
        return denied.iter().any(|flag| {
            let bytes = flag.as_bytes();
            if bytes.len() == 2 && bytes[0] == b'-' && bytes[1] != b'-' {
                let short = bytes[1] as char;
                return cluster.contains(short);
            }
            token == flag
                || token
                    .strip_prefix(flag.as_str())
                    .is_some_and(|tail| tail.starts_with('='))
        });
    }
    // Windows slash switches are case-insensitive (`dir /S`).
    denied
        .iter()
        .any(|flag| flag.starts_with('/') && token_lower == flag.to_ascii_lowercase())
}

fn token_is_sensitive(token: &str) -> bool {
    if is_sensitive_workspace_path(token) {
        return true;
    }
    if let Some((_, tail)) = token.split_once('=') {
        if is_sensitive_workspace_path(tail) {
            return true;
        }
    }
    if let Some((_, tail)) = token.rsplit_once(':') {
        if is_sensitive_workspace_path(tail) {
            return true;
        }
    }
    false
}

/// Splits on ASCII whitespace. A quote may only wrap a WHOLE token (it must start
/// at the token start and end at the token end) so `ca"t"` cannot disguise the
/// executable name. No escape sequences are interpreted.
fn tokenize(command: &str) -> Result<Vec<String>, &'static str> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = command.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if matches!(chars[i], '"' | '\'') {
            let quote = chars[i];
            let start = i + 1;
            let Some(len) = chars[start..].iter().position(|c| *c == quote) else {
                return Err("unterminated_quote");
            };
            let end = start + len;
            if end + 1 < chars.len() && !chars[end + 1].is_ascii_whitespace() {
                return Err("quote_inside_word");
            }
            tokens.push(chars[start..end].iter().collect());
            i = end + 1;
        } else {
            let start = i;
            while i < chars.len() && !chars[i].is_ascii_whitespace() {
                if matches!(chars[i], '"' | '\'') {
                    return Err("quote_inside_word");
                }
                i += 1;
            }
            tokens.push(chars[start..i].iter().collect());
        }
    }
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decide(cmd: &str) -> ExecPolicyDecision {
        ExecPolicy::builtin().evaluate(cmd)
    }
    fn family(cmd: &str) -> Option<String> {
        match decide(cmd) {
            ExecPolicyDecision::ReadOnly(m) => Some(m.family),
            ExecPolicyDecision::Opaque(_) => None,
        }
    }

    #[test]
    fn builtin_read_only_commands_match_their_family() {
        for (cmd, fam) in [
            ("git rev-parse --show-toplevel", "git_read"),
            ("git rev-parse --is-inside-work-tree", "git_read"),
            ("git rev-parse HEAD", "git_read"),
            ("git rev-parse --abbrev-ref HEAD", "git_read"),
            ("pwd", "fs_inspect"),
            ("cargo --version", "version_probe"),
            ("node --version", "version_probe"),
        ] {
            assert_eq!(family(cmd).as_deref(), Some(fam), "{cmd}");
        }
    }

    #[test]
    fn file_access_builds_and_unlisted_arguments_are_once_only() {
        for command in [
            "ls",
            "dir",
            "type file",
            "cat README.md",
            "wc README.md",
            "head file",
            "tail file",
            "tree",
            "where git",
            "which git",
            "findstr key file",
            "stat file",
            "rg key",
            "cat ../outside",
            "pwd -P",
            "pwd /etc",
            "cargo check",
            "cargo test --no-run",
            "cargo metadata",
            "cargo tree",
            "cargo pkgid",
            "cargo verify-project",
            "git status",
            "git log",
            "git show HEAD:file",
            "git diff --stat",
            "git diff --no-index a b",
            "git ls-files",
            "git rev-parse HEAD:file",
            "git rev-parse HEAD extra",
            "git rev-parse --parseopt",
            "git rev-parse --show-toplevel --git-dir",
            "git rev-parse --abbrev-ref",
        ] {
            assert!(family(command).is_none(), "{command}");
        }
    }

    #[test]
    fn metacharacters_and_attack_vectors_fall_back_to_opaque() {
        for cmd in [
            "git status && rm -rf x",
            "git status; whoami",
            "git status | cat",
            "git status > out.txt",
            "git status < in.txt",
            "git status & whoami",
            "echo `whoami`",
            "git log $(whoami)",
            "git status %PATH%",
            "git status !x",
            "git status ^& whoami",
            "FOO=bar git status",
            "git status\nwhoami",
            "cat .e*",
            "ls ?",
            "ls [a]",
            "ls src\\x",
            "git status ~",
            "ca\"t\" file",
            "git \"status",
            "git 'status",
            "git -c core.pager=sh status",
            "git --git-dir=/x status",
            "git diff --output=x",
            "git log --ext-diff",
            "rg --pre sh foo",
            "tail -f log",
            "cargo --config x check",
            "cargo test",
            "cargo build",
            "python script.py",
            "rm -rf x",
            "git commit -m x",
            "git push",
            "git checkout main",
            "cargo --version --verbose",
            "git --version --build-options",
            "cat .env",
            "cat .zen-agent/programs.toml",
            "type .zen-agent\\x",
            "cat \".env \"",
            "type .zen-agent/execpolicy.toml.",
            "cat id_rsa.",
            "cat .zen-agent/skills/../execpolicy.toml",
            "cat .zen-agent/execpolicy.toml::$DATA",
            "tail -qf log",
            "tail --fol=name log",
            "rg -nz pat",
            "rg -uz pat",
            "rg --hidden sk target",
            "rg --no-ignore pat",
            "rg -L pat target",
            "tree -o out.txt",
            "cargo --conf x check",
            "git --git-d=x status",
            "git branch --list -D old",
        ] {
            assert!(family(cmd).is_none(), "must be opaque: {cmd}");
        }
    }

    #[test]
    fn denied_flag_dominates_custom_match_and_ambiguity_fails_closed() {
        let mut policy = ExecPolicy::builtin();
        policy.rules.push(ReadOnlyRule {
            family: "custom_git_probe".to_owned(),
            executable: "git".to_owned(),
            subcommand_prefixes: vec![
                vec!["rev-parse".to_owned(), "HEAD".to_owned()],
                vec![
                    "log".to_owned(),
                    "-c".to_owned(),
                    "core.pager=sh".to_owned(),
                ],
            ],
            denied_flags: Vec::new(),
            version_only: false,
        });
        assert_eq!(
            policy.evaluate("git log -c core.pager=sh"),
            ExecPolicyDecision::Opaque("denied_flag")
        );
        assert_eq!(
            policy.evaluate("git rev-parse HEAD"),
            ExecPolicyDecision::Opaque("ambiguous_rule")
        );
    }

    #[test]
    fn digest_is_rule_order_independent_and_field_sensitive() {
        let builtin = ExecPolicy::builtin();
        let mut reordered = builtin.clone();
        reordered.rules.reverse();
        assert_eq!(builtin.digest(), reordered.digest());

        let mut changed_flag = builtin.clone();
        changed_flag.rules[0]
            .denied_flags
            .push("--example".to_owned());
        assert_ne!(builtin.digest(), changed_flag.digest());

        let mut changed_prefix = builtin.clone();
        changed_prefix.rules[0]
            .subcommand_prefixes
            .push(vec!["example".to_owned()]);
        assert_ne!(builtin.digest(), changed_prefix.digest());

        let mut changed_version = builtin.clone();
        changed_version.rules[0].version_only = !changed_version.rules[0].version_only;
        assert_ne!(builtin.digest(), changed_version.digest());

        let disabled = ExecPolicy::disabled();
        assert_ne!(builtin.digest(), disabled.digest());
    }

    #[test]
    fn quoted_arguments_with_spaces_are_supported_but_not_inside_words() {
        assert_eq!(
            tokenize("rg \"a b\" 'dir with space'").unwrap(),
            ["rg", "a b", "dir with space"]
        );
        assert_eq!(tokenize("rg a\"b c\""), Err("quote_inside_word"));
    }

    #[test]
    fn opaque_reason_codes_are_stable() {
        assert_eq!(
            decide("git status; ls"),
            ExecPolicyDecision::Opaque("metacharacter_present")
        );
        assert_eq!(
            decide("rm -rf x"),
            ExecPolicyDecision::Opaque("no_matching_rule")
        );
        assert_eq!(
            decide("git -c a=b status"),
            ExecPolicyDecision::Opaque("denied_flag")
        );
        assert_eq!(
            decide("cat .env"),
            ExecPolicyDecision::Opaque("sensitive_path_argument")
        );
    }
}
