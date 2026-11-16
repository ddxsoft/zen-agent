# v0.23.1 S3 审评修复计划

> **For agentic workers:** Follow `superpowers:test-driven-development`, `superpowers:dispatching-parallel-agents`, and `superpowers:verification-before-completion`. The user approved the six review recommendations; implement them in the current workspace without changing release readiness. Commit only on explicit user instruction.

**Goal:** 修正部署模板、初始化渲染和 Linux 实机验收入口的六项审评问题。

**Architecture:** 保持现有运行时安全边界。使用 Python 3 标准库按 JSON 字段生成配置、单次替换 Nginx 命名占位符；元数据放在 profile 的 sandbox-runtime 内，socket 使用规范路径。授权 fixture 与真实 Docker 验证入口各自明确职责，实机入口在缺依赖或未发现测试时失败。

**Tech Stack:** Bash, Python 3 stdlib, Rust/Cargo.

## Constraints

- 不改版本号，保持 `release_ready=false`。
- 不放宽 Docker 路径、身份或端点安全校验。
- Windows 测试不得声明 Linux/Docker/飞书实机验收通过。
- 保留现有 `.dsh-tmp/`，仅在用户明确要求后提交修复文件。

## Tasks

- [x] 在 `packaging/team/tests/test_init_team_node.py` 添加真实 Bash 初始化回归：默认元数据受限路径、规范 socket、端口排列、含 `&`/空格/引号/竖线的目录、已有 service.json 保留。
- [x] 运行上述测试，确认旧脚本的预期失败；添加 `render-team-config.py`，按 JSON 字段赋值，单次渲染 Nginx 模板，并更新 Bash 入口与部署说明。
- [x] 在适配器 Docker 合同测试中用部署模板路径布局验证元数据确实能通过真实构造器约束。
- [x] 修复 `team_auth.rs` 模拟 fixture 的伪实机分支；增加缺依赖即失败的 `verify-live.sh`，显式发现并执行三个 ignored live 测试及真实 Docker Workspace HTTP 测试。
- [x] 更新验收报告的精确命令、profile/CA/Git fixture 前提与测试范围；先跑入口回归再修复。
- [x] 运行 Python 回归、Bash 语法、Rust 配置/适配器/授权/Workspace 定向测试与格式检查。
- [x] 独立复查完整 diff，修复新问题后报告实际验证和未执行的实机检查。

## Evidence

- 旧实现：初始化 5 项测试出现 6 个预期断言失败；元数据布局 Rust 构造器回归返回 `BackendUnavailable`。
- 修复后：Python 13 项、Rust 31 项定向测试通过，Bash 语法、Rust 格式和 diff 检查通过。
- 独立审查发现 Nginx 不能用 `\$` 表示证书路径中的字面美元；新增失败用例后，在创建文件前拒绝含 `$` 的 profile，复查通过。
- Windows 实测覆盖 `&`/空格目录；Linux 特有文件名分支未在当前宿主机执行。真实 Docker/Nginx/飞书验证未执行，仍保持 `release_ready=false`。
