use std::path::PathBuf;

use crate::ZenAgentApp;

/// Test runtime plus the fixture locations that created it.
pub struct RuntimeTestContext {
    pub app: ZenAgentApp,
    pub database_url: String,
    pub workspace_root: PathBuf,
}
