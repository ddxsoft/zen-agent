use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct RemovalCase {
    pub removed_argv: Vec<String>,
    pub canonical_argv: Vec<String>,
    pub canonical_path: String,
}

pub fn cases() -> Vec<RemovalCase> {
    serde_json::from_str(include_str!("../fixtures/cli_v0_18_4/removed_roots.json"))
        .expect("valid v0.18.4 removal fixture")
}
