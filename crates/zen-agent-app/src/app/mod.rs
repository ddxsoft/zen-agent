pub(crate) mod action_link;
pub(crate) mod calibration_rollout;
pub(crate) mod composition;
mod context_signal;
pub(crate) mod contracts;
pub(crate) mod core_types;
pub(crate) mod frontier_rollout;
pub(crate) mod recall_rollout;
pub mod runtime;
pub mod runtime_builder;
mod runtime_options;
pub(crate) mod sandbox_process_bootstrap;
pub(crate) mod sandbox_process_bridge;
// Task 2 establishes the authority handoff; Task 3 consumes its admission and
// opaque continuation from the process product routes.
pub(crate) mod constrained_process_descriptor;
pub(crate) mod fixed_program_admission;
pub(crate) mod mcp_stdio_admission;
pub(crate) mod opaque_shell_admission;
pub(crate) mod policy_tool_approval_handoff;
pub(crate) mod program_async_manager;
pub(crate) mod program_run_recovery;
pub(crate) mod program_service;
#[cfg(test)]
mod sandbox_process_bridge_tests;
pub(crate) mod scoped_approval_handoff;
pub(crate) mod shell_async_manager;
#[cfg(test)]
mod shell_async_wiring_tests;
pub(crate) mod shell_output_offload;
pub(crate) mod services;
#[cfg(any(test, feature = "test-support"))]
pub mod test_builders;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod tool_hooks;
pub mod wiring;
pub(crate) mod workspace_readonly_browser;
