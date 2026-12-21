//! Shared Plan Mode and intercepting PreToolUse / PostToolUse hook chain.
//!
//! Both `zen-personal` and `zen-team` share this module through `zen-agent-app`.
//! Interceptors can inspect, rewrite tool inputs/outputs, or block tool calls
//! before side effects occur.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::ToolPermissionLevel;

use super::services::model_tool_call::is_parallel_read_only_tool;

#[derive(Debug, Clone)]
pub struct PreToolUseHookInput {
    pub session_id: String,
    pub task_id: String,
    pub tool_name: String,
    pub input_json: String,
    pub permission_level: ToolPermissionLevel,
    pub plan_mode: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreToolUseDecision {
    Allow,
    RewriteInput {
        input_json: String,
        note: Option<String>,
    },
    Block {
        reason_code: String,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreToolUseOutcome {
    Proceed {
        input_json: String,
        rewritten_by: Vec<String>,
    },
    Blocked {
        interceptor: String,
        reason_code: String,
        message: String,
    },
}

#[derive(Debug, Clone)]
pub struct PostToolUseHookInput {
    pub session_id: String,
    pub task_id: String,
    pub tool_name: String,
    pub input_json: String,
    pub output_json: String,
    pub succeeded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PostToolUseDecision {
    Keep,
    RewriteOutput {
        output_json: String,
        note: Option<String>,
    },
    Block {
        reason_code: String,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PostToolUseOutcome {
    Proceed {
        output_json: String,
        rewritten_by: Vec<String>,
    },
    Blocked {
        interceptor: String,
        reason_code: String,
        message: String,
    },
}

/// Blocking and rewriting tool-use hook contract executed around every tool invocation.
#[async_trait]
pub trait ToolUseInterceptor: Send + Sync {
    fn name(&self) -> &'static str;

    async fn pre_tool_use(&self, _input: &PreToolUseHookInput) -> Result<PreToolUseDecision> {
        Ok(PreToolUseDecision::Allow)
    }

    async fn post_tool_use(&self, _input: &PostToolUseHookInput) -> Result<PostToolUseDecision> {
        Ok(PostToolUseDecision::Keep)
    }
}

/// Ordered chain of [`ToolUseInterceptor`] hooks.
#[derive(Clone, Default)]
pub struct ToolHookChain {
    interceptors: Vec<Arc<dyn ToolUseInterceptor>>,
}

impl ToolHookChain {
    pub fn new() -> Self {
        Self {
            interceptors: vec![Arc::new(PlanModeGuardInterceptor)],
        }
    }

    pub fn with_interceptor(mut self, interceptor: Arc<dyn ToolUseInterceptor>) -> Self {
        self.interceptors.push(interceptor);
        self
    }

    pub fn push(&mut self, interceptor: Arc<dyn ToolUseInterceptor>) {
        self.interceptors.push(interceptor);
    }

    pub async fn run_pre_tool_use(
        &self,
        mut input: PreToolUseHookInput,
    ) -> Result<PreToolUseOutcome> {
        let mut rewritten_by = Vec::new();
        for interceptor in &self.interceptors {
            match interceptor.pre_tool_use(&input).await? {
                PreToolUseDecision::Allow => {}
                PreToolUseDecision::RewriteInput { input_json, .. } => {
                    input.input_json = input_json;
                    rewritten_by.push(interceptor.name().to_owned());
                }
                PreToolUseDecision::Block {
                    reason_code,
                    message,
                } => {
                    return Ok(PreToolUseOutcome::Blocked {
                        interceptor: interceptor.name().to_owned(),
                        reason_code,
                        message,
                    });
                }
            }
        }
        Ok(PreToolUseOutcome::Proceed {
            input_json: input.input_json,
            rewritten_by,
        })
    }

    pub async fn run_post_tool_use(
        &self,
        mut input: PostToolUseHookInput,
    ) -> Result<PostToolUseOutcome> {
        let mut rewritten_by = Vec::new();
        for interceptor in &self.interceptors {
            match interceptor.post_tool_use(&input).await? {
                PostToolUseDecision::Keep => {}
                PostToolUseDecision::RewriteOutput { output_json, .. } => {
                    input.output_json = output_json;
                    rewritten_by.push(interceptor.name().to_owned());
                }
                PostToolUseDecision::Block {
                    reason_code,
                    message,
                } => {
                    return Ok(PostToolUseOutcome::Blocked {
                        interceptor: interceptor.name().to_owned(),
                        reason_code,
                        message,
                    });
                }
            }
        }
        Ok(PostToolUseOutcome::Proceed {
            output_json: input.output_json,
            rewritten_by,
        })
    }
}

/// Tracks which sessions are currently in read-only Plan Mode.
#[derive(Debug, Default)]
pub struct PlanModeRegistry {
    default_enabled: AtomicBool,
    sessions: RwLock<std::collections::HashMap<String, bool>>,
}

impl PlanModeRegistry {
    pub fn new(default_enabled: bool) -> Self {
        Self {
            default_enabled: AtomicBool::new(default_enabled),
            sessions: RwLock::new(std::collections::HashMap::new()),
        }
    }

    pub fn set_default_enabled(&self, enabled: bool) {
        self.default_enabled.store(enabled, Ordering::Release);
    }

    pub(crate) fn default_enabled(&self) -> bool {
        self.default_enabled.load(Ordering::Acquire)
    }

    pub fn set_session_plan_mode(&self, session_id: &str, enabled: bool) {
        let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        guard.insert(session_id.to_owned(), enabled);
    }

    pub fn is_plan_mode(&self, session_id: &str) -> bool {
        let guard = self.sessions.read().unwrap_or_else(|e| e.into_inner());
        if let Some(&explicit) = guard.get(session_id) {
            return explicit;
        }
        self.default_enabled()
    }

    pub fn active_sessions(&self) -> Vec<String> {
        let mut list = self
            .sessions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter_map(|(id, &enabled)| enabled.then_some(id.clone()))
            .collect::<Vec<_>>();
        list.sort();
        list
    }
}

/// Returns `true` if a tool is read-only and permitted while Plan Mode is active.
pub fn is_plan_mode_allowed_tool(tool_name: &str, permission_level: &ToolPermissionLevel) -> bool {
    if tool_name == "knowledge.feedback"
        || tool_name == "native.shell.run"
        || tool_name == "native.program.run"
        || tool_name == "native.program.output_read"
        || tool_name == "native.program.poll"
        || tool_name == "native.program.cancel"
        || tool_name == "native.shell.cancel"
        || tool_name.ends_with(".__connect")
    {
        return false;
    }
    if *permission_level == ToolPermissionLevel::Read {
        return true;
    }
    if is_parallel_read_only_tool(tool_name) {
        return true;
    }
    matches!(
        tool_name,
        "memory.recall_on_demand"
            | "skill.recommend"
            | "skill.preview"
            | "skill.read_reference"
            | "knowledge.search"
            | "knowledge.fetch"
            | "knowledge.usage_report"
            | "native.web.search"
            | "native.web.fetch"
    )
}

/// Built-in interceptor that blocks any mutating or process-executing tool while Plan Mode is active.
pub struct PlanModeGuardInterceptor;

#[async_trait]
impl ToolUseInterceptor for PlanModeGuardInterceptor {
    fn name(&self) -> &'static str {
        "builtin.plan_mode_guard"
    }

    async fn pre_tool_use(&self, input: &PreToolUseHookInput) -> Result<PreToolUseDecision> {
        if !input.plan_mode {
            return Ok(PreToolUseDecision::Allow);
        }
        if is_plan_mode_allowed_tool(&input.tool_name, &input.permission_level) {
            return Ok(PreToolUseDecision::Allow);
        }
        Ok(PreToolUseDecision::Block {
            reason_code: "plan_mode.mutation_blocked".to_owned(),
            message: format!(
                "Plan Mode is active for session `{}`: mutating/execution tool `{}` is blocked. \
                 Present your plan to the user or exit Plan Mode before running mutating tools.",
                input.session_id, input.tool_name
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_mode_always_blocks_fixed_program_even_if_permission_read() {
        assert!(!is_plan_mode_allowed_tool(
            "native.program.run",
            &ToolPermissionLevel::Read
        ));
        assert!(!is_plan_mode_allowed_tool(
            "native.program.output_read",
            &ToolPermissionLevel::Read
        ));
        assert!(!is_plan_mode_allowed_tool(
            "native.program.poll",
            &ToolPermissionLevel::Read
        ));
        assert!(!is_plan_mode_allowed_tool(
            "native.program.cancel",
            &ToolPermissionLevel::Execute
        ));
        assert!(!is_plan_mode_allowed_tool(
            "native.shell.run",
            &ToolPermissionLevel::Read
        ));
        assert!(!is_plan_mode_allowed_tool(
            "native.shell.cancel",
            &ToolPermissionLevel::Execute
        ));
        assert!(is_plan_mode_allowed_tool(
            "native.shell.poll",
            &ToolPermissionLevel::Read
        ));
        assert!(is_plan_mode_allowed_tool(
            "native.shell.output_read",
            &ToolPermissionLevel::Read
        ));
        assert!(!is_plan_mode_allowed_tool(
            "native.shell.output_read",
            &ToolPermissionLevel::Execute
        ));
    }
}
