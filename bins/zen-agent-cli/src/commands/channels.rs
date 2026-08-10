//! Channel command facade over the existing shared helper implementation.

#[allow(unused_imports)]
pub(crate) use super::{
    run_channel_approve_command, run_channel_binding_status_command, run_channel_bindings_command,
    run_channel_decisions_command, run_channel_delivery_command, run_channel_delivery_tick_command,
    run_channel_ingress_diagnostics_command, run_channel_list_command,
    run_channel_pairing_list_command, run_channel_pairing_submit_command,
    run_channel_rebind_command, run_channel_reject_command, run_channel_reset_command,
    run_channel_set_enabled_command, run_channel_submit_command, run_channel_test_command,
    run_channel_threads_command, run_channel_trace_inspect_command, run_channel_trace_list_command,
    run_channel_transport_delivery_tick_command, run_channel_transport_poll_command,
    run_channel_transport_test_command, run_feishu_check_command, run_gateway_send_command,
};
