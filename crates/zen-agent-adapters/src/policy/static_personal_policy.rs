use anyhow::Result;
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;
use zen_agent_domain::{PolicyDecision, PolicyDecisionOutcome, ToolPolicyRequest};
use zen_agent_ports::PolicyEvaluatorPort;

#[derive(Debug, Default, Clone)]
pub struct StaticPersonalPolicyEvaluator;

impl StaticPersonalPolicyEvaluator {
    pub fn new() -> Self {
        Self
    }

    #[deprecated(note = "use StaticPersonalPolicyEvaluator::new()")]
    pub fn for_p4_m4() -> Self {
        Self::new()
    }
}

#[async_trait]
impl PolicyEvaluatorPort for StaticPersonalPolicyEvaluator {
    fn web_research_policy_revision(&self, decision: &PolicyDecision) -> Option<&str> {
        if decision.outcome != PolicyDecisionOutcome::RequireApproval
            || decision.sandbox_profile_name != "WEB_RETRIEVAL"
            || !matches!(
                decision.tool_name.as_str(),
                "native.web.search" | "native.web.fetch"
            )
        {
            return None;
        }
        static REVISION: OnceLock<String> = OnceLock::new();
        Some(REVISION.get_or_init(|| {
            let source = include_bytes!("static_personal_policy.rs");
            format!("sha256:{:x}", Sha256::digest(source))
        }))
    }

    async fn evaluate_tool_request(&self, request: ToolPolicyRequest) -> Result<PolicyDecision> {
        let decision = match request.tool_name.as_str() {
            "native.web.search" | "native.web.fetch" => {
                PolicyDecision::require_approval_with_sandbox(
                    &request.tool_name,
                    "external retrieval with provider usage",
                    "WEB_RETRIEVAL",
                )
            }
            "knowledge.search" | "knowledge.fetch" => PolicyDecision::allow_with_sandbox(
                &request.tool_name,
                "configured readonly knowledge",
                "KNOWLEDGE_CONFIGURED",
            ),
            "knowledge.usage_report" | "native.history.search" | "native.history.read" => {
                PolicyDecision::allow_with_sandbox(
                    &request.tool_name,
                    "session-scoped filesystem knowledge",
                    "WORKSPACE_READ",
                )
            }
            "knowledge.feedback" => PolicyDecision::require_approval_with_sandbox(
                &request.tool_name,
                "write scoped agent observation metadata",
                "WORKSPACE_READ",
            ),
            "native.echo" => {
                PolicyDecision::allow(&request.tool_name, "native high-frequency tool")
            }
            "ask_user_question" | "plan.submit" | "todo.write" => {
                PolicyDecision::allow(&request.tool_name, "session user interaction")
            }
            "native.agent.spawn" | "native.agent.list" | "native.agent.wait"
            | "native.agent.result" | "native.agent.cancel" => {
                PolicyDecision::allow(&request.tool_name, "task-scoped delegation")
            }
            "workspace.deliver_artifact"
            | "repository.prepare_publish"
            | "native.fs.read"
            | "native.fs.list"
            | "native.fs.glob"
            | "native.fs.grep"
            | "native.git.status"
            | "native.git.log"
            | "native.git.diff"
            | "native.git.show" => PolicyDecision::allow_with_sandbox(
                &request.tool_name,
                "workspace readonly context",
                "WORKSPACE_READ",
            ),
            "workspace.save_artifact"
            | "workspace.publish_document"
            | "repository.publish_branch"
            | "native.fs.write"
            | "native.fs.edit"
            | "native.fs.patch" => PolicyDecision::require_approval_with_sandbox(
                &request.tool_name,
                "workspace file mutation",
                "WORKSPACE_WRITE",
            ),
            "native.shell.run" => PolicyDecision::require_approval_with_sandbox(
                &request.tool_name,
                "workspace shell command",
                "WORKSPACE_SHELL",
            ),
            "native.shell.output_read" => PolicyDecision::allow_with_sandbox(
                &request.tool_name,
                "read redacted shell output",
                "WORKSPACE_READ",
            ),
            // Polling only observes a background shell handle owned by the
            // calling session: it is a read-only workspace observation and
            // never spawns a process.
            "native.shell.poll" => PolicyDecision::allow_with_sandbox(
                &request.tool_name,
                "poll a background shell handle owned by this session",
                "WORKSPACE_READ",
            ),
            // Cancel only signals an idempotent graceful interrupt to a handle
            // the same session already owns, so it rides the shell sandbox
            // without a second approval prompt.
            "native.shell.cancel" => PolicyDecision::allow_with_sandbox(
                &request.tool_name,
                "gracefully interrupt a background shell handle owned by this session",
                "WORKSPACE_SHELL",
            ),
            "native.program.run" => PolicyDecision::require_approval_with_sandbox(
                &request.tool_name,
                "managed local fixed program",
                "FIXED_PROGRAM",
            ),
            "native.program.output_read" => PolicyDecision::allow_with_sandbox(
                &request.tool_name,
                "read redacted managed program output",
                "WORKSPACE_READ",
            ),
            // Polling only reads one handle owned by the calling session: it is a
            // read-only workspace observation and never spawns a process.
            "native.program.poll" => PolicyDecision::allow_with_sandbox(
                &request.tool_name,
                "poll a managed program handle owned by this session",
                "WORKSPACE_READ",
            ),
            // Cancel only signals a graceful interrupt to a handle the same
            // session already owns; it cannot start work or mutate the workspace
            // directly, so it rides the shell sandbox without an extra prompt.
            "native.program.cancel" => PolicyDecision::allow_with_sandbox(
                &request.tool_name,
                "gracefully interrupt a managed program handle owned by this session",
                "WORKSPACE_SHELL",
            ),
            "memory.recall_on_demand" => PolicyDecision::require_approval(
                &request.tool_name,
                "explicit bounded memory recall",
            ),
            "legacy.echo" => {
                PolicyDecision::require_approval(&request.tool_name, "legacy compatibility tool")
            }
            tool_name
                if tool_name.starts_with("mcp.")
                    && tool_name.ends_with(".__connect") =>
            {
                PolicyDecision::require_approval_with_sandbox(
                    &request.tool_name,
                    "connect approved stdio MCP server under sandbox",
                    "LOCAL_PROCESS",
                )
            }
            tool_name
                if tool_name.starts_with("mcp.")
                    && request.mcp_risk_class.as_deref() == Some("read_only") =>
            {
                PolicyDecision::allow_with_sandbox(
                    &request.tool_name,
                    "read-only MCP tool",
                    "NO_EXTERNAL_ACCESS",
                )
            }
            tool_name
                if tool_name.starts_with("mcp.")
                    && request.mcp_risk_class.as_deref() == Some("write_workspace")
                    && request.mcp_grant_verified =>
            {
                PolicyDecision::require_approval_with_sandbox(
                    &request.tool_name,
                    "mcp.tool.mutation_grant_verified",
                    "WORKSPACE_WRITE",
                )
            }
            tool_name
                if tool_name.starts_with("mcp.")
                    && matches!(
                        request.mcp_risk_class.as_deref(),
                        Some("write_external" | "vcs_mutation")
                    )
                    && request.mcp_grant_verified =>
            {
                PolicyDecision::require_approval_with_sandbox(
                    &request.tool_name,
                    "mcp.tool.mutation_grant_verified",
                    "EXTERNAL_MUTATION",
                )
            }
            tool_name if tool_name.starts_with("mcp.") => PolicyDecision::deny(
                &request.tool_name,
                request
                    .mcp_grant_reason
                    .as_deref()
                    .unwrap_or("mcp.tool.grant_missing"),
            ),
            "skill.read_reference" => PolicyDecision::allow_with_sandbox(
                &request.tool_name,
                "read allowlisted skill reference documentation",
                "WORKSPACE_READ",
            ),
            tool_name if tool_name.starts_with("skill.") => {
                PolicyDecision::require_approval_with_sandbox(
                    &request.tool_name,
                    "local skill executable tool",
                    "LOCAL_PROCESS",
                )
            }
            "echo" => PolicyDecision::deny(
                &request.tool_name,
                "tool alias retired in p5-m4; use tool:native.echo or tool:legacy.echo",
            ),
            _ => PolicyDecision::deny(&request.tool_name, "tool is not allowlisted"),
        };
        Ok(PolicyDecision {
            estimated_tool_units: request.estimated_tool_units,
            ..decision
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(tool_name: &str) -> ToolPolicyRequest {
        ToolPolicyRequest::for_tool("workspace-1", "session-1", "task-1", tool_name, 1)
    }

    #[tokio::test]
    async fn static_personal_policy_allows_shell_poll_and_cancel() -> Result<()> {
        let evaluator = StaticPersonalPolicyEvaluator::new();
        let poll = evaluator
            .evaluate_tool_request(request("native.shell.poll"))
            .await?;
        assert_eq!(poll.outcome, PolicyDecisionOutcome::Allow);
        assert_eq!(poll.sandbox_profile_name, "WORKSPACE_READ");
        let cancel = evaluator
            .evaluate_tool_request(request("native.shell.cancel"))
            .await?;
        assert_eq!(cancel.outcome, PolicyDecisionOutcome::Allow);
        assert_eq!(cancel.sandbox_profile_name, "WORKSPACE_SHELL");
        Ok(())
    }

    #[tokio::test]
    async fn static_personal_policy_requires_external_mutation_approval_for_verified_remote_write()
    -> Result<()> {
        let evaluator = StaticPersonalPolicyEvaluator::new();
        for risk_class in ["write_external", "vcs_mutation"] {
            let mut req = request("mcp.github_remote.create_issue");
            req.mcp_risk_class = Some(risk_class.to_owned());
            req.mcp_grant_verified = true;
            let decision = evaluator.evaluate_tool_request(req).await?;
            assert_eq!(decision.outcome, PolicyDecisionOutcome::RequireApproval);
            assert_eq!(decision.sandbox_profile_name, "EXTERNAL_MUTATION");

            let mut unverified = request("mcp.github_remote.create_issue");
            unverified.mcp_risk_class = Some(risk_class.to_owned());
            unverified.mcp_grant_verified = false;
            unverified.mcp_grant_reason = Some("mcp.tool.grant_missing".to_owned());
            let denied = evaluator.evaluate_tool_request(unverified).await?;
            assert_eq!(denied.outcome, PolicyDecisionOutcome::Deny);
            assert_eq!(denied.reason, "mcp.tool.grant_missing");
        }
        Ok(())
    }
}
