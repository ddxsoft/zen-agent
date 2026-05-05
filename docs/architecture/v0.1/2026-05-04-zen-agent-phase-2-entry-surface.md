# Zen Agent Phase 2 Entry Surface

**Purpose:** 冻结 `Phase 2` 启动时可以直接复用的 `Phase 1` surfaces，避免在会话/runtime 闭环开始前重新设计 workspace、binary ownership 或 control-plane 基础边界。

**Scope:** 本文档只描述 `Phase 2` 的入口条件、复用面与增量扩展路径；不实现 session store、runtime event store、LLM turn loop、transcript streaming 或 resume/interrupt runtime。

## Surfaces Reused From Phase 1

- 继续复用 proto package `zenagent.control.v1`
- 继续复用 `HealthControl.Check`
- 继续复用 `RuntimeControl.GetVersion`
- 继续复用 `SessionControl.GetSessionShell`
- 继续复用 `zen-agent-service` 作为唯一运行时真相源
- 继续复用 `zen-agent-cli` / `zen-agent-tui` 作为 thin client

## Additive Expansion Path For Phase 2

- 在既有 `SessionControl` 之上增量扩展 `StartSession`
- 在既有 `SessionControl` 之上增量扩展 `SubmitPrompt`
- 为恢复/中断引入 `ResumeSession` 与 `InterruptSession`
- 为 transcript / streaming 建立 read-model / event-stream surface
- 为最小聊天闭环补齐 session store、runtime event store 与 service-owned turn loop

## Frontends Remain Thin

- `Phase 2` 的 transcript、stream、resume、interrupt 都必须来自后端 control-plane
- `zen-agent-cli` 与 `zen-agent-tui` 继续只消费远端状态，不得重新持有本地 session/runtime 事实
- 前端断开不影响 service 存活的 `P1-M3` 假设继续成立

## Still Deferred To Phase 3+

- 多任务 task lifecycle
- approval queue / task timeline
- background job orchestration
- tool activity lane
- scheduler 语义
