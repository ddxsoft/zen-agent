//! Reason code and policy revision for reusable workspace-write policy-tool approvals.

/// Marks a policy-tool request whose candidate is a reusable workspace-write
/// Session grant.
pub const POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE: &str = "policy_tool_workspace_session";

/// Dedicated policy revision for workspace-write Session requests. It is
/// intentionally separate from the once/session-program policy revision so
/// existing grants and pending requests are invalidated independently.
pub const POLICY_TOOL_WORKSPACE_SESSION_POLICY_REVISION: &str = "policy-tool-workspace-session-v1";
