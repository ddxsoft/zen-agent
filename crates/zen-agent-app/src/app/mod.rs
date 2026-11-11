pub(crate) mod calibration_rollout;
pub(crate) mod composition;
mod context_signal;
pub(crate) mod contracts;
pub(crate) mod coordinator;
pub(crate) mod core_types;
mod frontier_rollout;
pub(crate) mod recall_rollout;
pub mod runtime;
pub mod runtime_builder;
mod runtime_options;
pub(crate) mod sandbox_process_bootstrap;
pub(crate) mod sandbox_process_bridge;
// Task 2 establishes the authority handoff; Task 3 consumes its admission and
// opaque continuation from the process product routes.
#[doc(hidden)]
pub mod constrained_process_descriptor;
pub(crate) mod mcp_stdio_admission;
pub(crate) mod opaque_shell_admission;
pub(crate) mod policy_tool_approval_handoff;
pub(crate) mod readonly_git_admission;
pub mod readonly_git_runtime;
#[cfg(test)]
mod readonly_git_tests;
#[cfg(test)]
mod sandbox_process_bridge_tests;
pub(crate) mod scoped_approval_handoff;
pub(crate) mod services;
pub mod test_builders;
pub mod test_support;
pub mod wiring;
