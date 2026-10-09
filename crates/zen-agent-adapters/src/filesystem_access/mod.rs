pub(crate) mod bounded_io;
pub(crate) mod handles;
pub(crate) mod path_policy;

#[derive(Debug)]
pub(crate) enum FileAccessError {
    OutsideRoot,
    SensitivePath,
    LinkOrReparse,
    NonRegular,
    ResourceChanged,
    Io(std::io::Error),
}

impl std::fmt::Display for FileAccessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::OutsideRoot => "workspace boundary violation (readiness.path.workspace_boundary)",
            Self::SensitivePath => "sensitive path blocked (readiness.path.sensitive_path)",
            Self::LinkOrReparse => "readiness.path.link_or_reparse",
            Self::NonRegular => "readiness.path.non_regular",
            Self::ResourceChanged => "fs.resource_changed",
            Self::Io(_) => "fs.io_error",
        })
    }
}
impl std::error::Error for FileAccessError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}
impl From<std::io::Error> for FileAccessError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}
