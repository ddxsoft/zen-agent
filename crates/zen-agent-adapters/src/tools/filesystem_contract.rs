use serde::Deserialize;

pub(crate) fn decode_native_input<T: serde::de::DeserializeOwned>(
    input_json: &str,
) -> anyhow::Result<T> {
    Ok(serde_json::from_str(input_json)?)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FsReadInput {
    pub(crate) path: String,
    #[serde(default)]
    pub(crate) offset_bytes: u64,
    #[serde(default = "default_read_bytes")]
    pub(crate) max_bytes: usize,
    pub(crate) expected_version: Option<String>,
}

fn default_read_bytes() -> usize {
    65_536
}

#[derive(Debug, serde::Serialize, Deserialize)]
pub(crate) struct FsReadResult {
    pub path: String,
    pub content: String,
    pub bytes: u64,
    pub truncated: bool,
    pub offset_bytes: u64,
    pub returned_bytes: usize,
    pub next_offset_bytes: Option<u64>,
    pub file_version: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FsWriteInput {
    pub(crate) path: String,
    pub(crate) content: String,
    #[serde(default)]
    pub(crate) create_dirs: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FsListInput {
    pub(crate) path: String,
    pub(crate) max_depth: Option<usize>,
    pub(crate) limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FsGlobInput {
    pub(crate) pattern: String,
    #[serde(default = "default_glob_path")]
    pub(crate) path: String,
    pub(crate) limit: Option<usize>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FsGrepInput {
    pub(crate) query: String,
    #[serde(default = "default_glob_path")]
    pub(crate) path: String,
    #[serde(default = "default_grep_include")]
    pub(crate) include: String,
    #[serde(default = "default_case_sensitive")]
    pub(crate) case_sensitive: bool,
    pub(crate) context_lines: Option<usize>,
    pub(crate) limit: Option<usize>,
    pub(crate) max_file_bytes: Option<usize>,
}

fn default_glob_path() -> String {
    ".".to_owned()
}

fn default_grep_include() -> String {
    "**/*".to_owned()
}

fn default_case_sensitive() -> bool {
    true
}
