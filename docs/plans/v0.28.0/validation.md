# v0.28.0 个人版审批信任验收

2026-12-12，在 Windows 的 `master` 主工作区从 `bb552801` 顺序执行。仓库声明版本为 `0.26.0-rc.1`。六项探针的完整命令、退出码和观察见 [Phase 0 探针记录](probe.md)。

## 放行决定

| 门槛 | 状态 | 决定依据 |
| --- | --- | --- |
| G0 工作区写入 | **BLOCKED** | 新的 gRPC 探针实测普通回环连接可在原会话复用人工 Session grant。本次交互仍缺少独立可验证凭据。 |
| G0 结构化进程 | **BLOCKED** | Windows 报告平台验证器可用。服务仍缺少绑定授权的受保护确认入口，实机执行缺少合格的结构化夹具和已验证的 Docker 身份材料。 |
| G1 工作区自动审批 | **BLOCKED** | G0 文件门槛未达成。真实服务上的自动签发、来源和审计投影、降级后的恢复未验收。 |
| G2 结构化进程自动审批 | **BLOCKED** | G0 进程和 G1 均未达成。Windows 证据不全，macOS 和 Linux 未验收。合格生产工具契约为空。 |

**收口决定为方案 C。** 个人版继续使用监督审批，工作区自动信任和结构化进程自动信任均保持关闭。任务 15 的既有只读诊断和任务 16 的监督模式实测纳入本次验收。受 G0 阻塞的任务 7–14 和任务 15 新增的信任来源投影在本轮停止推进。自动信任配置、权威库迁移和新的 CLI/TUI 操作均未实施。本轮提交范围为测试和文档。

## 任务 15 既有诊断

| 命令 | 退出码 | 结果 |
| --- | --- | --- |
| `cargo test -p zen-agent-cli --test cli_args_smoke` | 0 | 4 项通过。 |
| `cargo test -p zen-agent-cli --test cli_args_smoke --test cli_typed_dispatch_smoke` | 101 → 0 | 在 `53a6bec0` 重现夹具的 `Send` 编译错误。夹具改用现有专用服务线程，保留实际 gRPC 服务和关闭流程。重跑 4 项参数和 2 项类型化联调通过。 |
| `cargo test -p zen-agent-cli --test v0210_skill_usage_cli_smoke skill_package_commands_run_against_unified_skill_control -- --exact` | 0 | 1 项通过，覆盖同一夹具的统一 SkillControl 分支。 |
| `cargo test -p zen-agent-tui-app --test workspace_session_approval_smoke --test approval_reducer_smoke` | 0 | 21 项通过。 |
| `cargo test -p zen-agent-proto --test proto_smoke` | 0 | 89 项通过。 |
| `zen session inspect --help`、`zen ops approval approve --help`、`zen session --help` | 0 | 实际二进制列出 JSON 查询及人工审批。当前会话命令没有自动信任操作。 |

`zen ops approval inspect` 要求团队身份。个人版继续使用 `zen session inspect` 查看会话审批状态。

## 任务 16 监督模式实测

用默认编译的兼容宿主 `zen-agent-service.exe serve` 启动本地回环服务，设置 `auth.mode = local_dev_single_user`、`chat_model.provider = stub`，使用独立的临时书稿目录、配置与 fenced SQLite。操作由真实 `zen.exe` 通过 gRPC 发出，退出码 `0`。以下命令均通过 `--profile-dir` 和 `--endpoint` 指向该临时服务，CLI 输出使用 `--output json`。

1. `zen session create` 创建会话。`zen ask --session-id <session-id> 'tool:native.fs.write {"path":"chapter-1.txt","content":"manual workspace smoke"}'` 返回 `PENDING` 和 `WAITING_APPROVAL`。落盘检查确认第一章文件尚不存在。
2. `zen ops approval approve <approval-request-id> --scope session` 返回 `APPROVED`、`effective_scope: session` 和 `COMPLETED`，第一章内容核对一致。
3. 使用原配置和 SQLite 重启后，`zen session inspect <session-id>` 在 JSON 的文本字段返回原会话 ID、原请求 `CONSUMED` 和 `SCOPED_AUTHORITY`。同会话发起第二个 `native.fs.write`，无须再次人工审批，返回 `COMPLETED` 并核对第二章内容。
4. 只读查询 SQLite `approval_audit_events_v1`，`REQUESTED`、`APPROVED`、`CONSUMED` 各两条。`approval_grants_v1` 有一条 grant，`use_count = 1`。现有人工 grant 的撤销、重授与审计故障已另由 Phase 0 SQLite 用例覆盖。

### Windows 个人版 Shell 补测

在 `80af98c4` 上默认构建 `zen-personal` 和 `zen`，使用 `zen-personal init-profile --root-dir <临时工作区>` 生成配置。确认 `approval.preset = supervised`、执行审计必需、Windows 原生沙箱已启用，再用 `zen-personal serve` 启动独立回环服务及 SQLite。

1. 用真实 `zen` 提交 `native.shell.run`，执行 Python 的 `--version`，返回 `WAITING_APPROVAL` 和 `PENDING`。尝试 `--scope session` 退出 `5`，服务返回 `INVALID_ARGUMENT` 和 `approval.scope.unavailable`。
2. 人工批准 `--scope once` 后任务完成。SQLite 有 `REQUESTED`、`APPROVED`、`CONSUMED` 各一条，以及一条无 grant 的成功执行意图，记录一次 `STARTING_RECORDED`。
3. 在同一会话提交 Python 的 `-V`，获得新的待审请求 ID。SQLite 只有一条 `REQUESTED`，执行意图为零条。

Pandoc、自动信任书稿流程和从自动配置回退的场景未实测。监督模式的原会话 ID 恢复已通过上述书稿实测验证。现有编辑和补丁、ACP/调度隔离、审计断路器与撤销历史由 Phase 0 回归覆盖。恢复步骤见 [个人版审批操作指南](../../operations/2026-12-12-personal-approval-trust-guide.md)。

## 任务 16 回归

| 命令 | 退出码 | 结果 |
| --- | --- | --- |
| `cargo fmt --all -- --check` | 1 | Windows 拒绝全仓 rustfmt 调用，返回 `os error 206`。修改过的集成测试用 `rustfmt --edition 2021 --check` 校验通过。检索单测所在的 `admission.rs` 有基线格式差异，已用 `bb552801` 的源文件重现。 |
| `cargo test -p zen-agent-core --test v0200_m1_security_profile_config` | 101 → 0 | Team 示例模板已移除飞书登录，旧断言仍要求该配置。更新断言后 17 项通过。 |
| `cargo test -p zen-agent-adapters --test policy_tool_approval_atomicity` | 101 → 101 → 0 | `consumed_state_survives_restart` 的历史 session 夹具缺少 owner，后续插入触发外键失败。临时填入普通 owner 又触发 `team.execution.denied`。改为当前个人版身份 `UserId::local_single_user()` 后 14 项通过。 |
| `cargo test -p zen-team --test team_edition_contract` | 101 → 0 | 旧配置夹具缺少 `plan_mode_default` 和 `subagents`，补全后 4 项通过。 |
| `cargo test -p zen-agent-service --test v0200_m6_ingress_transport_contract` | 0 | 2 项通过。 |
| `cargo test -p zen-agent-service --features test-support --test v0280_workspace_ingress_probe --test v0200_m6_ingress_transport_contract` | 0 | 补测 3 项通过。核对真实 gRPC、同会话复用、跨会话待审、文件和 SQLite 审计。 |
| `cargo test -p zen-agent-app --test v0200_m6_process_product_handoff` | 0 | 5 项通过。 |
| `cargo test -p zen-agent-app --lib constrained_process_descriptor::tests` | 0 | 3 项通过，覆盖固定输入、会话约束和执行前的内容复核。 |
| `cargo test -p zen-agent-adapters --test native_local_sandbox_p_m1_1_smoke` | 101 | Windows 测试夹具的显示路径校验失败，未进入沙箱执行。该独立回归在收口时保留失败记录。 |
| `cargo check -p zen-personal -p zen-team -p zen-agent-cli -p zen-agent-tui-app` | 0 | 四个默认发行目标通过检查，带有现有警告。未启用 `test-support`。 |
| `cargo clippy -p zen-agent-core -p zen-agent-ports -p zen-agent-adapters -p zen-agent-app -p zen-agent-service -p zen-agent-client -p zen-agent-cli -p zen-agent-tui-app --all-targets -- -D warnings` | 101 | `zen-agent-domain` 有 6 条基线 lint，包括 `web_research_grant.rs` 的 `clone_on_copy` 和 `document_delivery/exports.rs` 的 `large_enum_variant`。`zen-agent-client/src/session.rs:374` 有 `too_many_arguments`。后续目标未完成。 |
| `git diff --check bb552801..HEAD` | 0 | 本轮提交无空白错误。 |

P1 目标 `v0280_trust_persistence`、`v0280_workspace_trust`、`v0280_workspace_trust_product`、`v0280_trust_cli` 和 `v0280_trust_tui` 均因 G0 阻塞未创建、未运行。P2 测试依计划只在有合格契约并实现功能后运行。Phase 0 已运行既有的进程交接、一次性执行和续跑回归。

Cargo、rustfmt 和 Python 实测日志保存在 `D:/zen-agent-v0280-codex/validation`。Python 日志为 `continue-personal-shell.log`，同目录保留运行脚本 `personal-supervised-shell.ps1`。书稿实测产物位于同盘 `manual-smoke-2442de24aa3a4f878d6702fbe0b1e48f` 目录。两个临时服务均已停止。
