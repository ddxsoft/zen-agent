use std::{collections::BTreeMap, io::Read, path::Path};

use anyhow::{ensure, Context, Result};
use async_trait::async_trait;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    PolicyDecision, PolicyDecisionOutcome, ToolApprovalMode, ToolBackend, ToolPolicyRequest,
    ToolRiskClass, ToolSpec,
};
use zen_agent_ports::PolicyEvaluatorPort;

const MAX_POLICY_BYTES: usize = 64 * 1024;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyFile {
    schema_revision: u32,
    risk: FixedRiskDecisions,
    #[serde(default)]
    tools: BTreeMap<String, zen_agent_domain::TeamPolicyOverride>,
    #[serde(default)]
    web_research: WebResearchPolicy,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct WebResearchPolicy {
    allow_grants: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixedRiskDecisions {
    read_workspace: String,
    write_workspace: String,
    execute_process: String,
    external_mutation: String,
    sensitive_shared: String,
}

/// Startup-only team policy. Registry facts and execution bindings come from
/// the server; tool arguments and remote readOnly hints cannot lower a grade.
#[derive(Debug, Clone)]
pub struct TomlRiskPolicyEvaluator {
    revision: String,
    tools: BTreeMap<String, zen_agent_domain::TeamPolicyOverride>,
    allow_web_research_grants: bool,
}

impl TomlRiskPolicyEvaluator {
    pub fn load(path: &Path, registered_tools: &[ToolSpec]) -> Result<Self> {
        let mut source = String::new();
        std::fs::File::open(path)
            .context("policy.config_missing_or_unreadable")?
            .take((MAX_POLICY_BYTES + 1) as u64)
            .read_to_string(&mut source)
            .context("policy.config_unreadable")?;
        Self::from_toml(&source, registered_tools)
    }

    pub fn from_toml(source: &str, registered_tools: &[ToolSpec]) -> Result<Self> {
        ensure!(source.len() <= MAX_POLICY_BYTES, "policy.config_too_large");
        let file: PolicyFile = toml::from_str(source).context("policy.config_invalid")?;
        ensure!(file.schema_revision == 1, "policy.schema_unsupported");
        ensure!(
            [
                file.risk.read_workspace.as_str(),
                file.risk.write_workspace.as_str(),
                file.risk.execute_process.as_str(),
                file.risk.external_mutation.as_str(),
                file.risk.sensitive_shared.as_str(),
            ] == [
                "allow",
                "allow",
                "approve_session",
                "approve_once",
                "approve_maintainer"
            ],
            "policy.fixed_risk_decisions_required"
        );
        for (name, rule) in &file.tools {
            let tool = registered_tools
                .iter()
                .find(|tool| &tool.name == name)
                .with_context(|| format!("policy.override_unknown_tool: {name}"))?;
            ensure!(
                (rule.decision == "deny" && rule.risk_class.is_none())
                    || (rule.decision == "approve_maintainer"
                        && rule.risk_class == Some(ToolRiskClass::SensitiveShared)
                        && tool.effective_risk_class() == Some(ToolRiskClass::ExternalMutation)),
                "policy.override_invalid: {name}"
            );
        }
        Ok(Self {
            revision: format!("sha256:{:x}", Sha256::digest(source.as_bytes())),
            tools: file.tools,
            allow_web_research_grants: file.web_research.allow_grants,
        })
    }

    pub fn revision(&self) -> &str {
        &self.revision
    }

    /// Project the same effective grade into the trusted runtime catalog.
    pub fn annotate_registered_tool(&self, mut tool: ToolSpec) -> ToolSpec {
        tool.risk_class = self.registered_risk_class(&tool);
        tool
    }

    fn denied(&self, request: &ToolPolicyRequest, reason: &str) -> PolicyDecision {
        let mut decision = PolicyDecision::deny(&request.tool_name, reason);
        decision.estimated_tool_units = request.estimated_tool_units;
        decision.risk_class = request.risk_class;
        decision.policy_revision = Some(self.revision.clone());
        decision
    }
}

#[async_trait]
impl PolicyEvaluatorPort for TomlRiskPolicyEvaluator {
    fn team_policy_summary(&self) -> Option<zen_agent_domain::TeamPolicySummary> {
        Some(zen_agent_domain::TeamPolicySummary {
            revision: self.revision.clone(),
            risk: [
                ("read_workspace", "allow"),
                ("write_workspace", "allow"),
                ("execute_process", "approve_session"),
                ("external_mutation", "approve_once"),
                ("sensitive_shared", "approve_maintainer"),
            ].into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect(),
            tools: self.tools.clone(),
        })
    }
    fn policy_revision(&self) -> Option<&str> {
        Some(&self.revision)
    }
    fn web_research_policy_revision(&self, decision: &PolicyDecision) -> Option<&str> {
        (self.allow_web_research_grants
            && decision.outcome == PolicyDecisionOutcome::RequireApproval
            && decision.sandbox_profile_name == "WEB_RETRIEVAL"
            && decision.risk_class == Some(ToolRiskClass::ExternalMutation)
            && decision.approval_mode == Some(ToolApprovalMode::ApproveOnce)
            && decision.policy_revision.as_deref() == Some(self.revision())
            && matches!(
                decision.tool_name.as_str(),
                "native.web.search" | "native.web.fetch"
            ))
        .then_some(self.revision())
    }
    fn registered_risk_class(&self, tool: &ToolSpec) -> Option<ToolRiskClass> {
        let risk = tool.effective_risk_class()?;
        Some(if risk == ToolRiskClass::ExternalMutation
            && self.tools.get(&tool.name)
                .is_some_and(|rule| rule.decision == "approve_maintainer")
        {
            ToolRiskClass::SensitiveShared
        } else {
            risk
        })
    }

    async fn evaluate_tool_request(&self, request: ToolPolicyRequest) -> Result<PolicyDecision> {
        use ToolApprovalMode as Approval;
        use ToolRiskClass as Risk;
        if matches!(
            request.tool_name.as_str(),
            "native.program.run"
                | "native.program.output_read"
                | "native.program.poll"
                | "native.program.cancel"
                | "native.shell.output_read"
                | "native.shell.poll"
                | "native.shell.cancel"
        ) {
            return Ok(self.denied(&request, "program.team_edition_denied"));
        }
        let (Some(mut risk), Some(backend)) = (request.risk_class, &request.registered_backend)
        else {
            return Ok(self.denied(&request, "policy.registered_risk_required"));
        };
        let floor = match backend {
            ToolBackend::Mcp => Risk::ExternalMutation,
            ToolBackend::McpStdio
            | ToolBackend::LocalPluginExecutable
            | ToolBackend::LocalSkillExecutable => Risk::ExecuteProcess,
            _ if request.tool_name == "native.shell.run" => Risk::ExecuteProcess,
            _ => Risk::ReadWorkspace,
        };
        risk = risk.max(floor);
        match request.mcp_risk_class.as_deref() {
            Some("vcs_mutation" | "write_external") => risk = risk.max(Risk::ExternalMutation),
            Some("write_workspace") => risk = risk.max(Risk::WriteWorkspace),
            _ => {}
        }
        // Approval never replaces MCP mutation grants, and team edition never
        // permits MCP stdio write mode even when a personal grant appears verified.
        if matches!(backend, ToolBackend::Mcp | ToolBackend::McpStdio)
            && request
                .mcp_risk_class
                .as_deref()
                .is_some_and(|risk| risk != "read_only")
        {
            return Ok(self.denied(&request, "mcp.mutation.personal_edition_required"));
        }
        if let Some(rule) = self.tools.get(&request.tool_name) {
            if rule.decision == "deny" {
                return Ok(self.denied(&request, "policy.tool_denied"));
            }
            if !matches!(risk, Risk::ExternalMutation | Risk::SensitiveShared) {
                return Ok(self.denied(&request, "policy.override_risk_changed"));
            }
            risk = Risk::SensitiveShared;
        }
        if risk == Risk::ExecuteProcess
            && !request
                .execution_config_digest
                .as_deref()
                .is_some_and(|digest| {
                    digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
        {
            return Ok(self.denied(&request, "policy.execution_config_required"));
        }
        let mode = match risk {
            Risk::ReadWorkspace | Risk::WriteWorkspace => Approval::Allow,
            Risk::ExecuteProcess => Approval::ApproveSession,
            Risk::ExternalMutation => Approval::ApproveOnce,
            Risk::SensitiveShared => Approval::ApproveMaintainer,
        };
        let mut decision = if mode == Approval::Allow {
            PolicyDecision::allow(&request.tool_name, "policy.risk_allowed")
        } else {
            PolicyDecision::require_approval(&request.tool_name, "policy.risk_approval_required")
        };
        decision.sandbox_profile_name = match backend {
            ToolBackend::Mcp => "NO_EXTERNAL_ACCESS",
            ToolBackend::McpStdio
            | ToolBackend::LocalPluginExecutable
            | ToolBackend::LocalSkillExecutable => "LOCAL_PROCESS",
            _ => match request.tool_name.as_str() {
                "native.web.search" | "native.web.fetch" => "WEB_RETRIEVAL",
                "knowledge.search" | "knowledge.fetch" => "KNOWLEDGE_CONFIGURED",
                "native.shell.run" => "WORKSPACE_SHELL",
                _ if risk == Risk::ReadWorkspace => "WORKSPACE_READ",
                _ => "WORKSPACE_WRITE",
            },
        }
        .to_owned();
        decision.estimated_tool_units = request.estimated_tool_units;
        decision.risk_class = Some(risk);
        decision.approval_mode = Some(mode);
        decision.policy_revision = Some(self.revision.clone());
        Ok(decision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::{ToolInputSchema, ToolSpec};

    const POLICY: &str = include_str!("../../../../packaging/policies/team-risk-policy.toml");

    fn tool(name: &str, risk: ToolRiskClass) -> ToolSpec {
        ToolSpec::native(
            name,
            "registered test tool",
            ToolInputSchema::object(vec![("input".into(), "string".into())]),
        )
        .with_risk_class(risk)
    }

    #[tokio::test]
    async fn toml_risk_policy_hard_denies_shell_poll_and_cancel() -> Result<()> {
        let tools = vec![
            tool("native.shell.poll", ToolRiskClass::ReadWorkspace),
            tool("native.shell.cancel", ToolRiskClass::ExecuteProcess),
            tool(
                "workspace.publish_document",
                ToolRiskClass::ExternalMutation,
            ),
        ];
        let policy = TomlRiskPolicyEvaluator::from_toml(POLICY, &tools)?;
        for (index, name) in [
            (0usize, "native.shell.poll"),
            (1usize, "native.shell.cancel"),
        ] {
            let mut req = ToolPolicyRequest::test_tool(name).with_registered_tool(&tools[index]);
            req.execution_config_digest = Some("a".repeat(64));
            let decision = policy.evaluate_tool_request(req).await?;
            assert_eq!(decision.outcome, PolicyDecisionOutcome::Deny);
            assert_eq!(decision.reason, "program.team_edition_denied");
        }
        Ok(())
    }

    #[tokio::test]
    async fn toml_risk_policy_unconditionally_denies_mcp_mutation_in_team_edition() -> Result<()> {
        for backend in [ToolBackend::Mcp, ToolBackend::McpStdio] {
            let mut registered = tool("mcp.writer.write_doc", ToolRiskClass::WriteWorkspace)
                .with_backend(backend.clone());
            registered.name = "mcp.writer.write_doc".to_owned();
            let publish = tool(
                "workspace.publish_document",
                ToolRiskClass::ExternalMutation,
            );
            let policy =
                TomlRiskPolicyEvaluator::from_toml(POLICY, &[registered.clone(), publish])?;
            for verified in [false, true] {
                let mut req = ToolPolicyRequest::test_tool("mcp.writer.write_doc")
                    .with_registered_tool(&registered)
                    .with_mcp_risk_class("write_workspace")
                    .with_mcp_grant_verified(verified);
                req.execution_config_digest = Some("a".repeat(64));
                let decision = policy.evaluate_tool_request(req).await?;
                assert_eq!(decision.outcome, PolicyDecisionOutcome::Deny);
                assert_eq!(decision.reason, "mcp.mutation.personal_edition_required");
            }
        }
        Ok(())
    }
}
