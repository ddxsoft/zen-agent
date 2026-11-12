## Superpowers System

<EXTREMELY_IMPORTANT>
本项目默认首要技能（default primary skill）：**superpowers:using-superpowers**。

每次会话开始、以及每次用户请求后，在回复、提出澄清问题或执行任何工具/文件操作之前，必须先调用 `skill` 工具加载 `using-superpowers`（或它路由出的具体 superpowers 技能），再开始工作。没有例外，不因任务“看起来简单”而跳过。
</EXTREMELY_IMPORTANT>

### 强制规则

1. **先查技能**：只要任务与某 superpowers 技能有 ≥1% 可能相关，必须先调用 `skill` 工具加载该技能；不要用 Read 直接读 `SKILL.md` 代替。
2. **先声明再执行**：加载后简要说明「Using [技能名] to [目的]」，再严格按技能步骤执行；有 checklist 就逐项建 todo。
3. **优先级**：用户明确指令（含 AGENTS.md / 直接要求）> superpowers 技能 > 默认系统行为。
4. **禁止自我合理化**：「这只是小问题」「先探索代码」「我记得这个技能」「技能太重」——出现这些念头时必须停下，先调用技能。

### 场景路由（默认必查）

| 场景 | 技能 |
|------|------|
| 会话开始 / 不确定用哪个技能 | `using-superpowers` |
| 新功能、改行为、做设计 | `brainstorming` |
| 需要隔离工作区 / 执行计划前 | `using-git-worktrees` |
| 多步骤需求尚无计划 | `writing-plans` |
| 在当前会话执行实现计划 | `subagent-driven-development` |
| 在单独会话执行实现计划 | `executing-plans` |
| 写逻辑 / 修 bug | `test-driven-development` |
| 测试失败 / 异常行为 | `systematic-debugging` |
| 2+ 个独立子任务 | `dispatching-parallel-agents` |
| 完成任务 / 合并前审查 | `requesting-code-review` |
| 收到代码审查反馈 | `receiving-code-review` |
| 声称完成 / 提 PR 前 | `verification-before-completion` |
| 功能分支收尾 | `finishing-a-development-branch` |
| 创建 / 编辑 / 验证技能 | `writing-skills` |

标准工作流：`brainstorming` → `using-git-worktrees` → `writing-plans` → `subagent-driven-development` / `executing-plans` → `test-driven-development` → `requesting-code-review` → `verification-before-completion` → `finishing-a-development-branch`。

### 技能发现路径

DSH（本仓库以 DSH 为默认运行环境）按优先级从高到低扫描：

```text
<项目根>/.dsh/skills/     项目专属
<项目根>/.agents/skills/  项目共享
~/.dsh/skills/            个人全局
~/.agents/skills/         全局共享
```

Codex 通过全局技能目录发现 superpowers（Windows）：

```text
C:\Users\ddxso\.agents\skills\superpowers -> C:\Users\ddxso\.codex\superpowers\skills
```

注意：DSH 中技能名即目录名，不带前缀（如 `using-superpowers`）；Claude Code / Cursor 中使用 `superpowers:using-superpowers` 形式。不要运行已移除的 legacy `superpowers-codex bootstrap` 命令，也不要使用 `.codex/superpowers-codex` 路径。
