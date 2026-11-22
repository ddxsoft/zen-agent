# M3-T4 DTO 映射分类与跨端验证

## 1. M3-T4.1 映射台账

A 类按同名、同类型字段复制认定。递归列表仅在所有元素映射同为 A 类时纳入。B 类包含字段改名、协议解析、空值折叠、缺字段处理、错误映射、脱敏和大小预算。以下逐项覆盖 `mapping.rs` 与三个 gRPC `*_mappers.rs` 的生产函数，另列非映射的请求编排与固定错误构造辅助函数。

| 文件 | A 类宏直拷 | A 类手写直拷 | A 类递归列表 | B 类显式映射 | 其他函数 |
|---|---:|---:|---:|---:|---:|
| `mapping.rs` | 64 | 12 | 4 | 62 | 6 |
| `diagnostics_ecosystem_mappers.rs` | 21 | 0 | 0 | 48 | 0 |
| `ecosystem_event_mappers.rs` | 0 | 4 | 0 | 24 | 0 |
| `ingress_skill_mappers.rs` | 0 | 1 | 0 | 72 | 1 |

### `mapping.rs`

- **A 类宏直拷**
  `map_assistant_terminal_snapshot`, `map_autonomy_audit_event_snapshot`, `map_autonomy_decision_snapshot`,
  `map_autonomy_level_snapshot`, `map_background_job_snapshot`, `map_budget_usage_snapshot`,
  `map_channel_binding_decision_snapshot`, `map_channel_delivery_attempt_snapshot`, `map_channel_delivery_tick_snapshot`,
  `map_channel_delivery_worker_status_snapshot`, `map_channel_identity_binding_snapshot`,
  `map_channel_ingress_diagnostic_snapshot`, `map_channel_pairing_challenge_snapshot`, `map_channel_snapshot`,
  `map_channel_thread_binding_snapshot`, `map_channel_trace_list_item_snapshot`, `map_channel_trace_snapshot`,
  `map_channel_transport_delivery_tick_snapshot`, `map_channel_transport_poll_snapshot`, `map_channel_transport_test_snapshot`,
  `map_compatibility_entry_snapshot`, `map_delegation_scope_snapshot`, `map_dependency_preparation_snapshot`,
  `map_ecosystem_source_snapshot`, `map_ecosystem_tool_snapshot`, `map_executable_source_diagnostics_snapshot`,
  `map_executable_source_lifecycle_evidence`, `map_follow_up_snapshot`, `map_goal_memory_link_snapshot`,
  `map_knowledge_source_snapshot`, `map_learning_intent_source_snapshot`, `map_managed_runtime_status_snapshot`,
  `map_mcp_resource_read_outcome_snapshot`, `map_mcp_server_diagnostics_snapshot`, `map_mcp_tool_invoke_outcome_snapshot`,
  `map_memory_deposition_hygiene_snapshot`, `map_memory_evidence_provenance_snapshot`, `map_memory_recall_citation_snapshot`,
  `map_memory_recall_tool_diagnostics_snapshot`, `map_model_descriptor_snapshot`, `map_profile_explanation_snapshot`,
  `map_readiness_check_snapshot`, `map_readiness_summary_snapshot`, `map_reduction_metrics_rollup_key`,
  `map_remembered_approval_snapshot`, `map_runtime_cache_cleanup_evidence`, `map_runtime_cache_entry`,
  `map_schedule_intent_snapshot`, `map_scheduled_automation_run_snapshot`, `map_skill_authoring_diagnostic_issue_snapshot`,
  `map_skill_authoring_issue_counts`, `map_skill_catalog_lifecycle`, `map_skill_package_explanation_snapshot`,
  `map_skill_package_export_snapshot`, `map_skill_package_file_view_snapshot`, `map_skill_package_linked_file_snapshot`,
  `map_skill_package_state_snapshot`, `map_skill_recommendation_omitted_counts`, `map_stewardship_goal_snapshot`,
  `map_task_snapshot`, `map_tool_call_snapshot`, `map_tool_registry_conflict_snapshot`, `map_watch_trigger_snapshot`,
  `proto_runtime_cache_entry`。
- **A 类手写直拷**
  `map_external_source_trust_policy_snapshot`, `map_mcp_authorization_start`, `map_mcp_authorization_status`,
  `map_mcp_server_check_evidence`, `map_provider_check_evidence_snapshot`, `map_remote_catalog_entry_operator_snapshot`,
  `map_remote_registry_install_review_snapshot`, `map_remote_registry_refresh_snapshot`,
  `map_remote_registry_source_operator_snapshot`, `map_remote_registry_staged_proposal_snapshot`,
  `map_schedule_run_preview_snapshot`, `map_skill_package_summary_snapshot`。
- **A 类递归列表**
  `map_local_ecosystem_snapshot`, `map_runtime_cache_prune_proposal`, `map_skill_authoring_diagnostics_snapshot`,
  `proto_runtime_cache_prune_proposal`。
- **B 类显式映射**
  `map_aggregated_diagnostics_snapshot`, `map_approval_snapshot`, `map_canary_promotion_record_snapshot`,
  `map_dependency_preparation_proposal`, `map_executable_source_lifecycle_snapshot`, `map_knowledge_backend_snapshot`,
  `map_knowledge_check_snapshot`, `map_knowledge_hit_snapshot`, `map_knowledge_list_snapshot`, `map_knowledge_search_snapshot`,
  `map_learning_intent_route_result_snapshot`, `map_learning_intent_snapshot`, `map_mcp_runtime_diagnostics_snapshot`,
  `map_mcp_server_operator_snapshot`, `map_memory_deposition_diagnostics_snapshot`, `map_memory_evidence_snapshot`,
  `map_memory_importance_snapshot`, `map_memory_quality_snapshot`, `map_model_reliability_snapshot`, `map_profile_fact_snapshot`,
  `map_provider_profile_snapshot`, `map_provider_status_snapshot`, `map_readiness_snapshot`,
  `map_reduction_metrics_rollup_snapshot`, `map_runtime_event_delta_snapshot`, `map_runtime_source_policy_snapshot`,
  `map_sandbox_approval_protocol`, `map_session_list_item`, `map_session_skill_mutation_snapshot`,
  `map_session_skill_pending_proposal_snapshot`, `map_session_skill_state_snapshot`, `map_session_snapshot`,
  `map_skill_authoring_block_summary_snapshot`, `map_skill_authoring_check_snapshot`, `map_skill_authoring_create_snapshot`,
  `map_skill_authoring_dry_run_snapshot`, `map_skill_authoring_issue_snapshot`, `map_skill_authoring_requirement_snapshot`,
  `map_skill_authoring_would_require_snapshot`, `map_skill_candidate_snapshot`, `map_skill_catalog_diagnostics`,
  `map_skill_catalog_effectiveness`, `map_skill_catalog_entry_identity`, `map_skill_catalog_entry_snapshot`,
  `map_skill_catalog_explain_snapshot`, `map_skill_catalog_projection_snapshot`, `map_skill_catalog_readiness`,
  `map_skill_catalog_scope_metadata`, `map_skill_catalog_source_identity`, `map_skill_daily_action_item`,
  `map_skill_daily_plan_snapshot`, `map_skill_package_inspect_snapshot`, `map_skill_preview_snapshot`,
  `map_skill_recommendation_entry`, `map_skill_recommendation_snapshot`, `map_skill_registry_entry_snapshot`,
  `map_skill_version_snapshot`, `map_task_event_delta_snapshot`, `map_tool_diagnostics_entry_snapshot`,
  `map_tool_diagnostics_snapshot`, `map_typed_approval_summary`, `memory_quality_basis_points`。
- **其他函数**
  `invalid_knowledge_response`, `missing_skill_authoring_field`, `missing_skill_catalog_field`, `missing_skill_daily_plan_field`,
  `missing_skill_preview_field`, `missing_skill_recommendation_field`。

### `diagnostics_ecosystem_mappers.rs`

- **A 类宏直拷**
  `map_autonomy_audit_event_snapshot`, `map_autonomy_decision_snapshot`, `map_autonomy_level_snapshot`,
  `map_budget_usage_snapshot`, `map_channel_identity_binding_snapshot`, `map_channel_pairing_snapshot`,
  `map_channel_thread_binding_snapshot`, `map_channel_trace_list_item_snapshot`, `map_channel_trace_snapshot`,
  `map_delegation_scope_snapshot`, `map_draft_follow_up_resume_snapshot`, `map_follow_up_snapshot`,
  `map_goal_memory_link_snapshot`, `map_memory_recall_citation_snapshot`, `map_readiness_check_snapshot`,
  `map_readiness_summary_snapshot`, `map_schedule_intent_snapshot`, `map_scheduled_automation_run_snapshot`,
  `map_skill_package_export_snapshot`, `map_stewardship_goal_snapshot`, `map_task_graph_child_diagnostics_snapshot`。
- **B 类显式映射**
  `basis_points`, `map_aggregated_diagnostics_snapshot`, `map_approval_snapshot`, `map_background_job_snapshot`,
  `map_canary_promotion_record`, `map_canary_slo_verdict`, `map_channel_binding_decision_snapshot`,
  `map_channel_ingress_diagnostic_snapshot`, `map_channel_prompt_evidence_snapshot`, `map_channel_snapshot`,
  `map_context_control_evidence_v2`, `map_context_policy_source`, `map_context_reason`, `map_context_reason_values`,
  `map_delegated_task_plan_snapshot`, `map_delegated_task_scope_snapshot`, `map_external_source_trust_policy_snapshot`,
  `map_learning_intent_snapshot`, `map_memory_deposition_diagnostics_snapshot`, `map_memory_evidence_snapshot`,
  `map_memory_importance_snapshot`, `map_memory_quality_snapshot`, `map_memory_recall_tool_diagnostics_snapshot`,
  `map_profile_fact_snapshot`, `map_readiness_snapshot`, `map_reduction_metrics_rollup`, `map_schedule_run_preview_snapshot`,
  `map_session_snapshot`, `map_skill_candidate_snapshot`, `map_skill_registry_entry_snapshot`, `map_skill_version_snapshot`,
  `map_task_graph_diagnostics_snapshot`, `map_task_graph_resume_projection_snapshot`, `map_task_snapshot`,
  `map_typed_approval_summary`, `map_watch_trigger_snapshot`, `mcp_trust_invalid`, `memory_importance_signal_for_tag`,
  `memory_quality_adapter_path_rate`, `memory_quality_rate`, `memory_quality_rate_from_fraction`,
  `memory_quality_zero_match_bucket_rate`, `parse_canary_promotion_intent`, `parse_context_policy_source`,
  `parse_memory_importance_tag`, `parse_reduction_invocation_kind`, `proto_reduction_metrics_rollup_key_to_domain`,
  `semantic_enum_label`。

### `ecosystem_event_mappers.rs`

- **A 类手写直拷**
  `map_feishu_check_snapshot`, `map_remote_catalog_entry_operator_snapshot`, `map_remote_registry_install_review_snapshot`,
  `map_remote_registry_staged_proposal_snapshot`。
- **B 类显式映射**
  `credential_pool_from_config`, `map_executable_source_lifecycle_evidence`, `map_executable_source_lifecycle_snapshot`,
  `map_local_ecosystem_snapshot`, `map_mcp_authorization_revoke`, `map_mcp_authorization_start`, `map_mcp_authorization_status`,
  `map_mcp_pkce_authorization_start`, `map_mcp_runtime_diagnostics_snapshot`, `map_mcp_server_check_evidence`,
  `map_mcp_server_operator_snapshot`, `map_remote_registry_refresh_snapshot`, `map_remote_registry_source_operator_snapshot`,
  `map_runtime_event_snapshot`, `map_task_control_error`, `map_task_event_snapshot`, `map_tool_call_snapshot`,
  `map_tool_diagnostics_snapshot`, `mcp_authorization_next_action`, `mcp_device_authorization_job_state`,
  `mcp_pkce_authorization_job_state`, `project_model_reliability_snapshots`, `redact_approval_event_payload`,
  `team_resource_error`。

### `ingress_skill_mappers.rs`

- **A 类手写直拷**
  `map_gateway_submit_reply`。
- **B 类显式映射**
  `approval_scope_to_proto`, `dependency_declaration_from_request`, `dependency_declaration_from_values`, `limit_or_default`,
  `managed_runtime_bootstrap_evidence_json`, `managed_runtime_resolution_evidence_json`, `map_app_service_error`,
  `map_approval_error`, `map_cancel_turn_error`, `map_channel_ingress_reply`, `map_dependency_preparation_proposal`,
  `map_dependency_preparation_snapshot`, `map_explicit_skill_feedback_error`, `map_managed_runtime_status_snapshot`,
  `map_mcp_authorization_error`, `map_remote_registry_error`, `map_runtime_cache_cleanup_evidence`,
  `map_runtime_cache_entry_snapshot`, `map_runtime_cache_prune_proposal`, `map_runtime_source_policy_snapshot`,
  `map_session_skill_attachment_error`, `map_session_skill_mutation_snapshot`, `map_session_skill_pending_proposal_snapshot`,
  `map_session_skill_state_snapshot`, `map_skill_authoring_check_snapshot`, `map_skill_authoring_create_snapshot`,
  `map_skill_authoring_dry_run_snapshot`, `map_skill_authoring_error`, `map_skill_authoring_issue`,
  `map_skill_catalog_diagnostics`, `map_skill_catalog_effectiveness`, `map_skill_catalog_entry`,
  `map_skill_catalog_entry_identity`, `map_skill_catalog_error`, `map_skill_catalog_lifecycle`, `map_skill_catalog_projection`,
  `map_skill_catalog_readiness`, `map_skill_catalog_scope_metadata`, `map_skill_catalog_source_identity`,
  `map_skill_daily_action_item`, `map_skill_daily_plan_error`, `map_skill_daily_plan_snapshot`,
  `map_skill_effectiveness_feedback_snapshot`, `map_skill_effectiveness_read_error`, `map_skill_feedback_evidence`,
  `map_skill_lifecycle_error`, `map_skill_package_error`, `map_skill_preview_error`, `map_skill_preview_snapshot`,
  `map_skill_recommendation_entry`, `map_skill_recommendation_error`, `map_skill_recommendation_snapshot`,
  `map_start_session_error`, `map_stewardship_error`, `map_submit_ingress_error`, `map_submit_prompt_error`,
  `optional_non_blank`, `optional_non_empty`, `parse_dependency_review_decision`, `parse_managed_runtime_kind`,
  `parse_requested_approval_scope`, `parse_rfc3339`, `parse_runtime_cache_manifest_status`, `parse_runtime_cache_reason_code`,
  `parse_runtime_cache_verification_state`, `parse_session_skill_decision`, `parse_session_skill_operator_source`,
  `runtime_cache_entry_from_proto`, `runtime_cache_prune_proposal_from_proto`, `skill_format_wire`, `skill_scan_verdict_wire`,
  `skill_source_kind_wire`。
- **其他函数**
  `submit_prompt_with_ingress`。

## 2. M3-T4.2 映射精简

`lossless_struct_mapper!` 只接受同名字段，展开为结构体字面量。六处超出约束的客户端映射已恢复显式实现。`map_memory_deposition_diagnostics_snapshot` 的 `hygiene` 通过 `Option::map` 调用子映射，另外五处 Skill 映射调用 `from_wire` 解析状态或严重级别。其余 A 类中保留的手写直拷和递归列表仍按上表登记。

| 文件 | 精简前（`691375f3`） | 当前 | 净变化 | 使用宏的 A 类 |
|---|---:|---:|---:|---:|
| `mapping.rs` | 4,087 | 3,426 | -661 | 64 |
| `diagnostics_ecosystem_mappers.rs` | 1,858 | 1,638 | -220 | 21 |
| 合计 | 5,945 | 5,064 | -881 | 85 |

Scheduler 输入和输出的枚举解析属于 B 类。客户端接收短码、完整 Protobuf 名称、仅数字或仅文本的已知值，未知文本或编号与文本冲突时保留 `Unknown`。发出的已知执行状态使用数字及短码。服务端查询筛选和变更前置条件接受相同的已知编码，拒绝空、未知或冲突的状态值。服务端响应仍按既有格式发送数字及短码。

## 3. gRPC 模块门禁

`grpc_smoke::v0231_s1_grpc_modules_stay_under_line_ceiling` 检查 `src/grpc/` 至少有 8 个模块，且每个文件少于 2,200 行。当前共 9 个模块。

| 模块 | 当前行数 |
|---|---:|
| `channel_stewardship_control.rs` | 1,575 |
| `chat_model.rs` | 1,114 |
| `diagnostics_ecosystem_mappers.rs` | 1,638 |
| `ecosystem_event_mappers.rs` | 1,331 |
| `ingress_skill_mappers.rs` | 1,479 |
| `runtime_extension_control.rs` | 1,446 |
| `session_skill_control.rs` | 1,572 |
| `skill_usage.rs` | 113 |
| `task_knowledge_diagnostics_control.rs` | 1,772 |

## 4. 保护测试与跨端回归

在 Windows x64 上用 Rust 1.91.1 执行 `cargo +1.91.1 test --locked --offline -j2`，测试结果按目标列出。

| 测试目标 | 通过 | 失败 |
|---|---:|---:|
| `client_mapping_smoke` | 26 | 0 |
| `tui_compat_smoke` | 3 | 0 |
| `v0192_m4_context_evidence_client_smoke` | 3 | 0 |
| `v0192_m4_context_evidence_grpc_smoke` | 3 | 0 |
| `v0200_m6_approval_protocol_smoke` | 3 | 0 |
| `preview_bootstrap_smoke` | 5 | 0 |
| `cli_dispatch_boundary_smoke` | 11 | 0 |
| `cli_canonical_execution_source_contract` | 3 | 0 |
| `grpc_smoke::m3_t4_scheduler_client_round_trips_service_wire_enums`（精确匹配） | 1 | 0 |
| `grpc_smoke::v0231_s1_grpc_modules_stay_under_line_ceiling`（精确匹配） | 1 | 0 |
| `v0192_m4_context_evidence_contract` | 7 | 0 |
| `v0192_m4_context_evidence_wire_smoke` | 12 | 0 |
| **合计** | **78** | **0** |

- 客户端测试覆盖空字符串与 `None`、0 值、缺失必填子消息和旧格式诊断兼容。新增的枚举矩阵覆盖六组 Scheduler 枚举。修复前测试复现 `READY` 映射成 `Unknown("READY")`。
- Scheduler gRPC 往返启动真实服务并提交后台任务，检查禁用状态、队列筛选、执行状态及租约、CLI 使用的 JSON 序列化，以及真实的取消回执。修复前测试复现 `DISABLED` 映射成 `Unknown("DISABLED")`。
- Context Evidence gRPC 测试用 fenced SQLite 存储工厂打开测试配置的状态目录，写入类型错误与根载荷超过 8192 字节的 V2 证据。两个场景都返回 `legacy_flat_fallback`、`context_evidence_projection_degraded` 和旧版 provider/model 字段，正常证据继续返回 V2。原用例误将状态目录作为单文件 SQLite 打开，触发 `SQLITE_CANTOPEN_ISDIR`。
- CLI 按计划运行两个定向契约。完整 `cli_smoke` 历史记录包含 44 个未配置 `auth.mode` 的旧夹具差异。
