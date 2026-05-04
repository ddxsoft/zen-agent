mod compression;

pub use compression::{
    compress_transcript_for_context, ContextCompressionDecision, ContextCompressionPolicy,
};
use zen_agent_domain::WorkspaceId;

pub fn bootstrap_workspace(id: &str) -> WorkspaceId {
    WorkspaceId(id.to_owned())
}
