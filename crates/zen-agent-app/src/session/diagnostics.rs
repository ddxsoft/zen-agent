pub(crate) fn client_safe_relative_path(path: Option<String>) -> Option<String> {
    let path = path?;
    if path.trim().is_empty() {
        return None;
    }
    let normalized = path.replace('\\', "/");
    if normalized.starts_with('/') || normalized.contains(":/") || normalized.contains("../") {
        return None;
    }
    Some(normalized)
}
