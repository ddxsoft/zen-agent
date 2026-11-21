# M3-T4 DTO 纯复制映射分类审计、保护测试与精简证据

- 对应任务：`M3-T4`（`M3-T4.1`、`M3-T4.2`，RD09）
- 分支：`master`
- 目标目录：`target/v024-m1/win10-x64-rust1991/default`
- 平台：Windows 10 x64 (`rustc 1.99.1`)

---

## 1. M3-T4.1：Client 与 gRPC DTO 映射分类审计与协议边界保护

### 1.1 映射函数 A 类（同名无损复制）vs B 类（有语义转换/校验/预算/脱敏）分类台账

| 文件 | 重构前行数 | 总函数数 | A 类（纯同名无损复制 / 含递归列表映射） | B 类（保留显式手写） |
|---|---:|---:|---|---|
| `crates/zen-agent-client/src/mapping.rs` | 4,087 | 148 | **70 处（1,021 行）**：64 处纯同名直拷（934 行，如 `map_task_snapshot`、`map_budget_usage_snapshot`、`map_channel_*`、`map_stewardship_goal_snapshot`、`map_watch_trigger_snapshot`、`map_schedule_intent_snapshot`、`map_scheduled_automation_run_snapshot`、`map_executable_source_diagnostics_snapshot`、`map_mcp_server_diagnostics_snapshot`、`map_readiness_*`、`map_autonomy_*`、`map_skill_package_*` 等）+ 6 处仅含子映射递归的同名复制（87 行） | **78 处**：包含 `non_empty` / `non_zero` / `non_zero_i64`、未知枚举保留（`ApprovalScopeSnapshot`、`ContextEvidenceReasonSnapshot`、`Scheduler*`）、必填子消息拒绝（`ClientError::InvalidResponse` / `MISSING_FIELD`）、`context_evidence_v2` 脱敏与字段重命名 |
| `bins/zen-agent-service/src/grpc/diagnostics_ecosystem_mappers.rs` | 1,858 | 69 | **21 处（323 行）**：纯同名直拷（如 `map_task_graph_child_diagnostics_snapshot`、`map_channel_identity_binding_snapshot`、`map_channel_thread_binding_snapshot`、`map_channel_pairing_snapshot`、`map_channel_trace_snapshot`、`map_draft_follow_up_resume_snapshot`、`map_stewardship_goal_snapshot`、`map_follow_up_snapshot`、`map_schedule_intent_snapshot`、`map_scheduled_automation_run_snapshot`、`map_goal_memory_link_snapshot`、`map_readiness_check_snapshot`、`map_readiness_summary_snapshot`、`map_autonomy_*`、`map_budget_usage_snapshot`、`map_memory_recall_citation_snapshot`、`map_skill_package_export_snapshot`） | **48 处**：包含 M2-T5 `context_evidence_wire` 8192B 根预算与安全语料脱敏、`unwrap_or_default`、枚举/数值转换、质量分率计算与状态映射 |
| `bins/zen-agent-service/src/grpc/ecosystem_event_mappers.rs` | 1,331 | 28 | **0 处** | **28 处**：均涉及 `as u64` / `as i64` 转换、`unwrap_or_default`、事件载荷脱敏与类型分支 |
| `bins/zen-agent-service/src/grpc/ingress_skill_mappers.rs` | 1,479 | 73 | **1 处（11 行）**：`map_gateway_submit_reply` | **72 处**：全部为 `tonic::Status` 错误映射、枚举/时间戳解析（`parse_*`）、`optional_non_empty`/`limit_or_default` 与跨层域校验 |
| `bins/zen-agent-service/src/grpc/task_knowledge_diagnostics_control.rs` | 1,758 | 28 | **0 处** | **28 处**：全部为 gRPC 控制面 handler 与 Team 鉴权/错误处理边界 |

> **架构红线声明**：`zen-agent-domain` 领域类型不直接暴露为 gRPC/Client 协议类型；全部 B 类语义转换、脱敏与 8192B Wire 预算逻辑维持显式手写。

### 1.2 `bins/zen-agent-service/src/grpc/` 模块清单与行数基线（M3-T4.1 实测）

`grpc_smoke::v0231_s1_grpc_modules_stay_under_line_ceiling` 实际检查 `src/grpc/` 子模块数量 `>= 8` 且每个文件行数 `< 2,200`（不构成精确 9 模块断言，后续若无计划增删模块须另行审阅）。当前 9 个模块基线行数：

| 模块 | M3-T4.1 基线行数 | 上限 (< 2,200) |
|---|---:|---|
| `channel_stewardship_control.rs` | 1,575 | PASS |
| `chat_model.rs` | 1,114 | PASS |
| `diagnostics_ecosystem_mappers.rs` | 1,858 | PASS |
| `ecosystem_event_mappers.rs` | 1,331 | PASS |
| `ingress_skill_mappers.rs` | 1,479 | PASS |
| `runtime_extension_control.rs` | 1,446 | PASS |
| `session_skill_control.rs` | 1,572 | PASS |
| `skill_usage.rs` | 113 | PASS |
| `task_knowledge_diagnostics_control.rs` | 1,758 | PASS |

### 1.3 M3-T4.1 保护测试增补与验证记录

- 新增/补强保护测试：
  - `crates/zen-agent-client/tests/client_mapping_smoke.rs`：
    - `m3_t41_optional_empty_and_zero_helpers_keep_semantic_distinction`（`non_empty` / `non_zero` / `non_zero_i64` 语义区分）
    - `m3_t41_unknown_and_unspecified_scheduler_enums_never_collapse_to_success_defaults`（`Unspecified (0)` 与未知 tag `999` 均不折叠为 `Succeeded`/`Healthy`/`Active`）
    - `m3_t41_profile_fact_mapping_preserves_empty_string_vs_none_semantics`（真实 tonic `ProfileControl` 验证 `ProfileFactSnapshot::workspace_id`/`disabled_reason` 的 `"" -> None` 与 `value`/`explanation` 原样空串严格区分，并覆盖 Class A `explain_profile_fact`）
  - `crates/zen-agent-client/tests/v0192_m4_context_evidence_client_smoke.rs`：
    - 补强 `"zero-legacy"`（验证 `0 -> None` 与 `"" -> None`）与 `"missing-session"`（验证缺失必填 `session` 子消息返回 `ClientError::RpcFailed { code: "MISSING_FIELD", .. }`，不静默默认构造）。
- 验证命令结果：
  - `cargo test --locked --offline -j1 -p zen-agent-client --target-dir target/v024-m1/win10-x64-rust1991/default --test client_mapping_smoke --test tui_compat_smoke --test v0192_m4_context_evidence_client_smoke -- --nocapture --test-threads=1`（因 tonic 内存测试服务绑定 `127.0.0.1:0`，单条命令按规则在沙箱外执行）→ **`client_mapping_smoke`: `25 passed; 0 failed`**，**`tui_compat_smoke`: `3 passed; 0 failed`**，**`v0192_m4_context_evidence_client_smoke`: `3 passed; 0 failed`**
  - `cargo test --locked --offline -j1 -p zen-agent-service --target-dir target/v024-m1/win10-x64-rust1991/default --test v0200_m6_approval_protocol_smoke -- --nocapture --test-threads=1` → **`3 passed; 0 failed`**
  - `cargo test --locked --offline -j1 -p zen-agent-service --target-dir target/v024-m1/win10-x64-rust1991/default --test v0192_m4_context_evidence_grpc_smoke -- --nocapture --test-threads=1`（沙箱外执行）→ **`2 passed; 1 failed`**（两项纯映射与脱敏预算测试 `pure_mapper_bounds_unknown_semantic_strings_and_leakage`、`pure_mapper_preserves_evaluation_shape_and_future_reduction_stage` 全部通过；既有基线失败：`grpc_diagnostics_exposes_attempt_v2_and_degrades_malformed_optional_v2` 在 fenced 状态目录上直连 SQLite 触发 code 526 `SQLITE_CANTOPEN_ISDIR`，与本次改动无关，如实记录）
  - `cargo test --locked --offline -j1 -p zen-agent-service --target-dir target/v024-m1/win10-x64-rust1991/default --test grpc_smoke v0231_s1_grpc_modules_stay_under_line_ceiling -- --exact --nocapture --test-threads=1` → **`1 passed; 0 failed`**（实际发现并执行 1 项测试）

---

## 2. M3-T4.2：A 类同名无损映射精简与跨端回归

### 2.1 精简结果与文件行数前后对照

仅对已审计的 A 类纯同名无损映射引入局部声明式宏 `lossless_struct_mapper!`（编译期穷举字段校验，展开为完全等价的结构体字面量），全部 B 类语义转换、枚举解析、必填子消息校验、脱敏与 8192B Wire 预算逻辑维持显式手写；`ingress_skill_mappers.rs` 仅含 1 处 11 行 A 类映射（`map_gateway_submit_reply`），不为其额外引入宏定义以避免净增样板。

| 文件 | 精简前行数 | 精简后行数 | 净变化 | 转换的 A 类映射数 | B 类改动数 |
|---|---:|---:|---:|---:|---:|
| `crates/zen-agent-client/src/mapping.rs` | 4,087 | 3,386 | **-701** | 70（64 纯直拷 + 6 含子映射递归） | 0 |
| `bins/zen-agent-service/src/grpc/diagnostics_ecosystem_mappers.rs` | 1,858 | 1,638 | **-220** | 21（纯直拷） | 0 |
| **合计** | **5,945** | **5,024** | **-921** | **91** | **0** |

`bins/zen-agent-service/src/grpc/` 全部 9 个模块维持原结构且均远低于 2,200 行上限（最高 `task_knowledge_diagnostics_control.rs` 1,758 行、`diagnostics_ecosystem_mappers.rs` 降至 1,638 行）。

### 2.2 M3-T4.2 跨端全量验证记录

- **Client**：
  - `cargo test --locked --offline -j1 -p zen-agent-client --target-dir target/v024-m1/win10-x64-rust1991/default --test client_mapping_smoke --test tui_compat_smoke --test v0192_m4_context_evidence_client_smoke -- --nocapture --test-threads=1`（先沙箱 `--no-run` 编译 0 新增警告，后因 tonic `127.0.0.1:0` 环回限制单条命令沙箱外运行）→
    - `client_mapping_smoke`: **`25 passed; 0 failed`**
    - `tui_compat_smoke`: **`3 passed; 0 failed`**
    - `v0192_m4_context_evidence_client_smoke`: **`3 passed; 0 failed`**
- **Service**：
  - `cargo test --locked --offline -j1 -p zen-agent-service --target-dir target/v024-m1/win10-x64-rust1991/default --test v0200_m6_approval_protocol_smoke -- --nocapture --test-threads=1` → **`3 passed; 0 failed`**
  - `cargo test --locked --offline -j1 -p zen-agent-service --target-dir target/v024-m1/win10-x64-rust1991/default --test grpc_smoke v0231_s1_grpc_modules_stay_under_line_ceiling -- --exact --nocapture --test-threads=1` → **`1 passed; 0 failed`**（非零发现通过）
  - `cargo test --locked --offline -j1 -p zen-agent-service --target-dir target/v024-m1/win10-x64-rust1991/default --test v0192_m4_context_evidence_grpc_smoke -- --nocapture --test-threads=1` → **`2 passed; 1 failed`**（两项纯映射/脱敏预算测试全通过；live server 用例维持既有基线差异）
- **TUI**：
  - `cargo test --locked --offline -j1 -p zen-agent-tui-app --target-dir target/v024-m1/win10-x64-rust1991/default --test preview_bootstrap_smoke -- --nocapture --test-threads=1` → **`5 passed; 0 failed`**
- **CLI**：
  - `cargo test --locked --offline -j1 -p zen-agent-cli --target-dir target/v024-m1/win10-x64-rust1991/default --test cli_dispatch_boundary_smoke --test cli_canonical_execution_source_contract -- --nocapture --test-threads=1` →
    - `cli_canonical_execution_source_contract`: **`3 passed; 0 failed`**
    - `cli_dispatch_boundary_smoke`: **`11 passed; 0 failed`**
  - （注：历史 `cli_smoke` 另有 44 项 pre-v0.20 fixture 未配置 `auth.mode` 的既有基线差异，按 M0/M2 基线沿用不掩盖。）
- **告警基线**：`zen-agent-client (lib)` 与 `zen-agent-service (lib)` 均 0 代码告警；`zen-agent-app (lib)` 保持基线 26（0 新增）。
