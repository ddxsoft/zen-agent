# P3-M5 Phase 3 Closure And Long-Running Runtime Entry Freeze Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在 `P3-M1` 到 `P3-M4` 已经落地的任务生命周期、工具活动与审批、后台 job / scheduler、任务控制面之上，完成 `Phase 3` 的工程收口，把“前端断开后后端继续执行、重连后恢复观察、多任务等待态语义清晰可查”冻结成稳定 contract，为 `Phase 4` 的 memory / compression / tool hardening 提供不再回退的运行时入口。

**Architecture:** 当前仓库已经具备 `TaskControl`、task / approval / background job stores、scheduler tick、session interrupt / resume、thin-client reconnect smoke 等分散能力。`P3-M5` 不再引入新的业务子系统，而是把这些既有能力收敛成一套稳定的长期后台运行入口：集成回归必须覆盖跨 `task -> tool activity -> approval -> background job -> reconnect observation` 的完整链路；断连后继续执行与重连恢复观察必须成为正式端到端 contract；同时输出一份 `Phase 3` closure 文档，把状态机、等待态、可观察/可取消/可恢复边界和明确后移到 `Phase 4` 的事项一次性说清楚。

**Tech Stack:** Rust workspace, tokio, tonic, SQLite, sqlx, serde, serde_json, uuid, time, async-trait, clap, ratatui, cargo test

## 当前代码基线

截至当前仓库 `P3-M4` 已落地状态：

- `crates/zen-agent-app` 已具备：
  - 显式 task lifecycle
  - tool activity / approval runtime
  - background job registration 与 scheduler tick
  - `list_tasks()` / `get_task()` / `cancel_task()` / `list_task_events_after()`
- `crates/zen-agent-proto` / `bins/zen-agent-service` 已正式暴露：
  - `TaskControl`
  - `ListTasks`
  - `GetTask`
  - `CancelTask`
  - `WatchTaskEvents`
- 现有 smoke 已分散覆盖：
  - session interrupt / resume
  - reconnect replay from event cursor
  - frontend disconnect does not stop service
  - background prompt continues after client disconnect
  - task control, approval, background job 等局部 contract
- `crates/zen-agent-app/src/service_shell.rs` 当前 phase 已冻结为 `p3-m4`

因此，`P3-M5` 的真实缺口不是继续发明新 RPC，而是：

1. 把分散的 Phase 3 能力合并成正式的集成回归证据
2. 把“断连继续执行、重连恢复观察”从局部 smoke 提升为 task-centric 端到端 contract
3. 把 task state、waiting semantics、session interrupt、approval waiting、background waiting 统一文档化
4. 冻结 `Phase 3` 入口面，避免 `Phase 4` 再回头修改 runtime truth source

## P3-M5 约束摘要

- `P3-M5` 是 `Phase 3` 收口，不是 `Phase 4` 提前实现
- 不新增 memory、compression、tool migration、policy/budget/sandbox hardening
- 不引入 task retry、priority、search、pagination、operator cockpit
- 继续坚持 `service` 是运行时真相源，frontend 只消费 control-plane
- “长期后台运行入口冻结”指 contract 冻结，不要求在本里程碑做复杂 daemonization / deployment packaging

## 推荐切片

推荐把 `P3-M5` 落成 6 个窄任务：

1. 先用失败测试冻结 `Phase 3` 收口 contract
2. 再补 app 层的 phase-3 集成回归 harness
3. 再补 gRPC 端到端的断连继续执行与重连恢复观察 smoke
4. 再让 CLI / TUI 对长期后台运行入口形成最小验收面
5. 再冻结 service shell / phase marker 与统一回归命令
6. 最后输出 `Phase 3` closure 文档并明确 `Phase 4` 延后项

### Task 1: 冻结 P3-M5 收口 contract 的失败测试

**Files:**
- Create: `crates/zen-agent-app/tests/phase3_closure_runtime_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`

**Step 1: 先把 Phase 3 收口需要的外显结果写成失败测试**

Representative tests:

```rust
// crates/zen-agent-app/tests/phase3_closure_runtime_smoke.rs
use anyhow::Result;

#[tokio::test]
async fn phase3_runtime_chain_survives_disconnect_and_recovers_task_visibility() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    let submitted = service
        .submit_prompt(started.session_id.clone(), "background:approval:deploy prod".to_owned())
        .await?;

    let tasks_before = service.list_tasks().await?;
    assert!(tasks_before.iter().any(|task| task.task_id == submitted.task_id));

    let approval = service
        .list_pending_approval_requests()
        .await?
        .into_iter()
        .find(|item| item.task_id == submitted.task_id)
        .expect("approval should exist");
    service
        .respond_approval(approval.approval_request_id.clone(), true, Some("approved".to_owned()))
        .await?;

    let ran = service
        .run_due_background_jobs_once(time::OffsetDateTime::now_utc())
        .await?;
    assert_eq!(ran.executed_job_count, 1);

    let recovered = service.get_task(submitted.task_id.clone()).await?;
    assert_eq!(recovered.unwrap().lifecycle_state, "COMPLETED");
    Ok(())
}
```

```rust
// bins/zen-agent-service/tests/grpc_smoke.rs
#[tokio::test]
async fn grpc_disconnect_then_reconnect_recovers_task_and_background_progress() -> Result<()> {
    use zen_agent_proto::control::{
        approval_control_client::ApprovalControlClient,
        session_control_client::SessionControlClient,
        task_control_client::TaskControlClient,
        ListTasksRequest, StartSessionRequest, SubmitPromptRequest, WatchTaskEventsRequest,
    };

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let mut tasks = TaskControlClient::connect(endpoint.clone()).await?;
    let mut approvals = ApprovalControlClient::connect(endpoint.clone()).await?;

    let started = session.start_session(StartSessionRequest {}).await?.into_inner();
    let submitted = session
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "approval:background:ship release".to_owned(),
        })
        .await?
        .into_inner();

    let mut stream = tasks
        .watch_task_events(WatchTaskEventsRequest {
            task_id: submitted.task_id.clone(),
            after_sequence_no: 0,
        })
        .await?
        .into_inner();
    drop(stream);

    // complete approval and tick scheduler while no watcher is connected
    // reconnect from cursor and recover final task state

    let listed = tasks.list_tasks(ListTasksRequest {}).await?.into_inner();
    assert!(listed.tasks.iter().any(|task| task.task_id == submitted.task_id));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: 固定本里程碑必须成立的结果**

测试里应明确以下外显 contract：

- 同一个 task 可以跨 approval waiting、background waiting、completed 几个阶段推进
- 观察端断开后，后端仍然继续推进 task / approval / background job
- 重连后可以通过 snapshot + event delta 恢复 task 可见性
- `service_shell` phase 必须从 `p3-m4` 进入 `p3-m5`
- thin clients 至少有一个稳定 smoke 可以证明“后台仍在跑，重连还能看见”

**Step 3: 运行失败测试确认缺口仍存在**

Run: `cargo test -p zen-agent-app --test phase3_closure_runtime_smoke`  
Expected: FAIL because integrated phase-3 closure harness does not yet exist.

Run: `cargo test -p zen-agent-service --test grpc_smoke`  
Expected: FAIL after adding new reconnect + task recovery assertions.

Run: `cargo test -p zen-agent-cli --test cli_smoke`  
Expected: FAIL after adding long-running recovery smoke expectation.

Run: `cargo test -p zen-agent-tui --test tui_smoke`  
Expected: FAIL after adding task-board reconnect expectation.

Run: `cargo test -p zen-agent-app --test service_shell_smoke`  
Expected: FAIL because phase still reports `p3-m4`.

**Step 4: Commit**

```bash
git add crates/zen-agent-app/tests/phase3_closure_runtime_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs crates/zen-agent-app/tests/service_shell_smoke.rs
git commit -m "test: freeze p3 m5 phase 3 closure contract"
```

### Task 2: 补 app 层的 Phase 3 集成回归 harness

**Files:**
- Create: `crates/zen-agent-app/tests/phase3_closure_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/task_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/background_job_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`
- Modify: `crates/zen-agent-app/src/service_shell.rs`

**Step 1: 新增单条集成链路测试，覆盖 Phase 3 的核心运行时事实**

建议至少补 3 类 app-level 集成回归：

- `task -> approval -> respond -> background job -> completed`
- `interrupt / resume` 不破坏 pending approval 与 pending background job
- `list_tasks()` / `get_task()` / `list_task_events_after()` 在链路结束后仍能恢复完整 task summary

Representative shape:

```rust
#[tokio::test]
async fn approval_then_background_flow_finishes_as_completed_task() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    let submitted = service
        .submit_prompt(started.session_id.clone(), "approval:background:deploy prod".to_owned())
        .await?;

    // assert WAITING_APPROVAL, approve, scheduler tick, assert COMPLETED
    Ok(())
}
```

**Step 2: 把已有分散 smoke 提升成“阶段回归资产”**

这里不需要推翻已有测试，而是把现有能力重新组织成 `P3-M5` 可验收证据：

- `task_runtime_smoke.rs` 保留最小 task lifecycle 证明
- `tool_approval_runtime_smoke.rs` 强调 waiting approval 的显式语义
- `background_job_runtime_smoke.rs` 强调 scheduler / pending job / canceled job contract
- `resume_interrupt_smoke.rs` 强调 session gate 不破坏 task truth
- 新增 `phase3_closure_runtime_smoke.rs` 负责把这些能力串成长期后台运行链路

**Step 3: 更新 phase marker**

`crates/zen-agent-app/src/service_shell.rs` 应将 `phase` 从 `p3-m4` 升级到 `p3-m5`，并保持 RPC surface 不膨胀，只冻结已存在 contract。

**Step 4: 运行 app tests**

Run: `cargo test -p zen-agent-app --test task_runtime_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test tool_approval_runtime_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test background_job_runtime_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test resume_interrupt_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test phase3_closure_runtime_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test service_shell_smoke`  
Expected: PASS with `p3-m5`.

**Step 5: Commit**

```bash
git add crates/zen-agent-app
git commit -m "test: add phase 3 closure runtime regression harness"
```

### Task 3: 补 gRPC 端到端断连继续执行与重连恢复观察 smoke

**Files:**
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`

**Step 1: 在现有 gRPC smoke 之上补真正的 task-centric reconnect e2e**

当前仓库已经有：

- `grpc_reconnect_replays_missed_interrupt_and_resume_events_from_sequence_cursor`
- `grpc_background_prompt_completes_after_scheduler_tick_without_client_connection`
- `grpc_watch_task_events_streams_incremental_task_deltas`

`P3-M5` 要补的是把这几个点合并成“任务链路在断连期间继续执行，重连后恢复观察”的正式证据。

建议新增 / 加强以下测试：

- `grpc_disconnect_then_reconnect_recovers_task_and_background_progress`
- `grpc_disconnect_during_waiting_approval_recovers_pending_task_snapshot`
- `grpc_reconnect_watch_task_events_replays_from_cursor_after_background_completion`

**Step 2: 保持 gRPC 实现只做最小必要修补**

如果实现缺口出现，优先做这些最小修补：

- 修正 `WatchTaskEvents` poll loop 的 cursor 推进
- 确保 `GetTask` / `ListTasks` 能反映 approval/background 最新状态
- 确保断连不会依赖 stream 存活来推进后台 job

不要在这里引入新的订阅基础设施、broker 或 durable ack 协议。

**Step 3: 运行 gRPC smoke**

Run: `cargo test -p zen-agent-service --test grpc_smoke`  
Expected: PASS with task reconnect / recovery evidence included.

**Step 4: Commit**

```bash
git add bins/zen-agent-service
git commit -m "test: add p3 m5 grpc reconnect recovery coverage"
```

### Task 4: 为 CLI / TUI 补长期后台运行入口的最小验收面

**Files:**
- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/lib.rs`
- Modify: `bins/zen-agent-tui/src/main.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: CLI 增加一个“恢复观察”级别的 smoke contract**

`P3-M5` 不要求 CLI 新增大量命令。重点是让现有 surface 形成可回归的后台运行入口，建议至少固定：

- `tasks` 在断连前后都能看到同一 task 的状态变化
- `watch-task` 中断后，重新 watch 仍可从 cursor 后看到增量
- `task <task_id>` 能在后台推进后读到最终状态

必要时可以只补测试和极小输出修正，不要扩命令树。

**Step 2: TUI 增加 task board reconnect recovery 的 smoke contract**

`P3-M5` 的 TUI 目标仍然是最小观察面，不做完整工作台。建议固定：

- `--view tasks` 在重连后仍可渲染恢复出的 task state
- task board 能显示 `WAITING_APPROVAL -> COMPLETED` 或 `PLANNED -> CANCELED` 的收口状态
- status shell 的 phase / supported RPCs 与后端保持一致

**Step 3: 运行 thin-client tests**

Run: `cargo test -p zen-agent-cli --test cli_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-tui --test tui_smoke`  
Expected: PASS

**Step 4: Commit**

```bash
git add bins/zen-agent-cli bins/zen-agent-tui
git commit -m "test: freeze thin-client long-running runtime entry surface"
```

### Task 5: 冻结统一回归入口与 Phase 3 runtime entry surface

**Files:**
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md`

**Step 1: 冻结 service shell 为 `p3-m5`**

这里的目标不是再加 RPC，而是让 `service shell` 对外明确：

- 当前阶段是 `p3-m5`
- `TaskControl` / `ApprovalControl` / `SessionControl` 的组合已经构成长期后台运行入口
- 下一阶段的扩展会建立在此入口之上，而不是回退到 session-only truth

**Step 2: 整理统一回归命令**

建议把 `P3-M5` 的最终验收命令冻结为：

- `cargo fmt --check`
- `cargo check --workspace`
- `cargo test -p zen-agent-app --test task_runtime_smoke`
- `cargo test -p zen-agent-app --test tool_approval_runtime_smoke`
- `cargo test -p zen-agent-app --test background_job_runtime_smoke`
- `cargo test -p zen-agent-app --test resume_interrupt_smoke`
- `cargo test -p zen-agent-app --test phase3_closure_runtime_smoke`
- `cargo test -p zen-agent-service --test grpc_smoke`
- `cargo test -p zen-agent-cli --test cli_smoke`
- `cargo test -p zen-agent-tui --test tui_smoke`
- `cargo test --workspace`

**Step 3: Commit**

```bash
git add crates/zen-agent-app/src/service_shell.rs crates/zen-agent-app/tests/service_shell_smoke.rs docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md
git commit -m "docs: freeze p3 m5 runtime entry surface"
```

### Task 6: 输出 `Phase 3` closure 文档，并明确 `Phase 4` 延后项

**Files:**
- Create: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-closure.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`

**Step 1: 新建 Phase 3 closure 文档**

文档至少包含：

- `Purpose` / `Scope`
- 已冻结的 runtime truth source
- task lifecycle 状态机
- waiting semantics：
  - `WAITING_TOOL`
  - `WAITING_APPROVAL`
  - `PLANNED` with pending background job
  - interrupted session gate 与 task truth 的关系
- 可观察 contract：
  - session snapshot / transcript / session events
  - task snapshot / task events / task list
- 可控制 contract：
  - respond approval
  - cancel task
  - interrupt / resume session
- 前端断开与重连恢复语义
- 明确后移到 `Phase 4` 的项：
  - memory
  - compression / recovery hardening
  - tool migration / policy / sandbox / budget hardening
  - hard-kill / retry / priority / queue policy

Suggested sections:

```md
## What Phase 3 Freezes

- task-centered runtime truth
- backend-owned long-running execution
- explicit waiting semantics
- task/session observation and recovery surfaces
```

```md
## Still Deferred To Phase 4

- memory and compression
- tool hardening and migration
- policy / sandbox / budget contract
- advanced queueing, retry, priority, hard-kill
```

**Step 2: 在 milestones 和 roadmap 里回链 closure**

需要补齐：

- `P3-M5` 的实施计划链接
- `Phase 3` closure 文档链接
- roadmap 中 `Phase 3` 关键文档列表补上 closure 文档

**Step 3: 运行最终验收命令**

Run: `cargo fmt --check`  
Expected: PASS

Run: `cargo check --workspace`  
Expected: PASS

Run: `cargo test --workspace`  
Expected: PASS

Run: `rg -n "p3-m5|Phase 3 closure|long-running runtime|disconnect|reconnect|TaskControl" bins crates docs/architecture docs/plans`  
Expected: PASS with code and docs both discoverable.

**Step 4: 检查没有越里程碑膨胀**

Run: `rg -n "memory|compression|tool migration|budget|sandbox|retry|priority|hard-kill|pagination|search" crates bins docs/architecture docs/plans`  
Expected: only docs mention deferred scope, no real `Phase 4` runtime implementation added in `P3-M5`.

**Step 5: Commit**

```bash
git add docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-closure.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md
git commit -m "docs: close phase 3 long-running runtime baseline"
```

## 交付定义

完成本计划后，`P3-M5` 应具备以下可验收结果：

- `Phase 3` 已有一套可运行的统一集成回归证据，而不是分散的局部 smoke
- “前端断开后后端继续执行，重连后恢复观察” 成为明确 task-centric contract
- `service shell` phase 进入 `p3-m5`
- 至少一份 `Phase 3` closure 文档明确描述状态机、等待态、观察面、控制面与后移项
- `Phase 4` 可以在稳定的长期后台运行入口之上推进，而不是重新定义 runtime truth source

## 非目标

- 不在本计划中实现 memory
- 不在本计划中实现 compression / context recovery hardening
- 不在本计划中实现工具迁移或工具策略硬化
- 不在本计划中实现 advanced retry / priority / queueing policy
- 不在本计划中实现 running model/tool hard-kill
- 不在本计划中实现新的 dashboard / cockpit / operator UI

## 执行方式建议

- 严格按 `superpowers:executing-plans` 逐任务推进，每个切片先写失败测试，再做最小实现
- 优先把现有分散 smoke 升级成收口证据，不要另起一套并行测试体系
- 如果实现缺口出现，先修 runtime truth 与 cursor / projection 问题，不要抢先上 `Phase 4` 功能
- 把 `P3-M5` 理解为 contract freeze，而不是 feature expansion
- 进入 `Phase 4` 前，不应再修改 `Phase 3` 的基本任务/等待/观察面定义
