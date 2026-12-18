//! Pure validation of the optional `native.shell.run` `cwd_relative` input.

use anyhow::Result;

pub const MAX_SHELL_CWD_BYTES: usize = 512;

/// Returns the normalized relative directory (`"."` for the authorization root).
///
/// Lexical checks only; the filesystem checks (existence, symlink/junction,
/// canonical-prefix containment) live in the admission layer.
pub fn normalize_cwd_relative(value: Option<&str>) -> Result<String> {
    let Some(raw) = value else {
        return Ok(".".to_owned());
    };
    let invalid = || anyhow::anyhow!("opaque_shell.cwd_invalid");
    if raw.is_empty()
        || raw.len() > MAX_SHELL_CWD_BYTES
        || raw.chars().any(is_unsafe_cwd_char)
    {
        return Err(invalid());
    }
    if raw.contains('\\') || raw.contains(':') || raw.starts_with('/') {
        return Err(invalid());
    }
    let mut parts = Vec::new();
    for part in raw.split('/') {
        match part {
            "" | "." => continue,
            ".." => return Err(invalid()),
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return Ok(".".to_owned());
    }
    Ok(parts.join("/"))
}

/// Rejects control characters plus invisible format/bidi/line-separator
/// characters that can spoof the approval-card display line.
fn is_unsafe_cwd_char(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{00AD}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{206F}'
                | '\u{FEFF}'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_dot_and_normalized_relative_dirs() {
        assert_eq!(normalize_cwd_relative(None).unwrap(), ".");
        assert_eq!(normalize_cwd_relative(Some(".")).unwrap(), ".");
        assert_eq!(normalize_cwd_relative(Some("crates/app")).unwrap(), "crates/app");
        assert_eq!(normalize_cwd_relative(Some("./crates//app/")).unwrap(), "crates/app");
        assert_eq!(normalize_cwd_relative(Some("中文 目录/sub dir")).unwrap(), "中文 目录/sub dir");
    }

    #[test]
    fn rejects_unsafe_cwd_values() {
        for bad in [
            "", "..", "a/../b", "/etc", "C:\\x", "C:x", "\\\\srv\\share", "a\\b",
            "a\0b", "a\nb", "sub/C:", "a/C:/b", "a\u{202E}b", "a\u{2028}b",
            &"x".repeat(513),
        ] {
            let err = normalize_cwd_relative(Some(bad)).unwrap_err();
            assert_eq!(err.to_string(), "opaque_shell.cwd_invalid", "input: {bad:?}");
        }
    }
}
