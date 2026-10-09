use super::FileAccessError;
use std::path::{Component, Path};

pub(crate) fn is_sensitive_path(path: &Path) -> bool {
    let normalized = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    let parts: Vec<_> = normalized
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    if parts
        .iter()
        .any(|part| *part == ".ssh" || *part == ".env" || part.starts_with(".env."))
    {
        return true;
    }
    parts.last().is_some_and(|name| {
        matches!(
            *name,
            "id_rsa" | "id_ed25519" | "credentials" | "credentials.json" | "token"
        ) || name.starts_with("secrets.")
    })
}

pub(crate) fn validate_path_syntax(path: &Path) -> Result<(), FileAccessError> {
    let text = path.to_string_lossy();
    if text.contains('\0') || text.starts_with("\\\\?\\") || text.starts_with("\\\\.\\") {
        return Err(FileAccessError::OutsideRoot);
    }
    for component in path.components() {
        if let Component::Normal(name) = component {
            if name.to_string_lossy().contains(':') {
                return Err(FileAccessError::SensitivePath);
            }
            #[cfg(windows)]
            {
                let component = name.to_string_lossy();
                let stem = component
                    .split('.')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_uppercase();
                if component.ends_with(['.', ' '])
                    || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                    || (stem.len() == 4
                        && (stem.starts_with("COM") || stem.starts_with("LPT"))
                        && stem.as_bytes()[3].is_ascii_digit())
                {
                    return Err(FileAccessError::OutsideRoot);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn path_policy_blocks_nested_credentials_but_not_normal_hidden_files() {
        for path in [
            "config/.env",
            "config/.env.local",
            "CONFIG/.ENV",
            "config\\.env",
            ".ssh",
            "config/.ssh/key",
            "config/.env/file",
            "config/token",
        ] {
            assert!(is_sensitive_path(Path::new(path)), "{path}");
        }
        for path in ["config/.editorconfig", "src/environment.rs", "docs/env.md"] {
            assert!(!is_sensitive_path(Path::new(path)), "{path}");
        }
        assert!(validate_path_syntax(Path::new("note.txt:secret")).is_err());
        assert!(validate_path_syntax(Path::new("note\0.txt")).is_err());
        assert!(validate_path_syntax(Path::new("\\\\.\\NUL")).is_err());
        #[cfg(windows)]
        assert!(validate_path_syntax(Path::new("E:\\project\\note.txt")).is_ok());
    }
}
