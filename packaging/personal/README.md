# `zen-personal` 个人单机版打包与初始化指南

本目录提供个人单机版（Windows / macOS / Linux）的工作区初始化脚本、校验测试与发行包说明。

## 发行产物三件套

通过 [packaging/editions/build-zen-personal.sh](../editions/build-zen-personal.sh) 构建：

- `zen-personal`：单用户本地守护进程与本地 profile CLI（fail-closed 强制 `auth.mode = "local_dev_single_user"`，拒绝 `team_enforced` 与 `[feishu]` 配置）
- `zen`（`zen-agent-cli`）：轻量交互式终端 CLI + 内嵌 TUI（零后端运行时/SQLite 依赖）
- `zen-agent-acp`：本地 IDE ACP 协议桥接

## 快速初始化工作区

方式一（使用已编译二进制）：

```bash
zen-personal init-profile --root-dir .
zen-personal serve --profile-dir ./.zen-agent
```

方式二（使用跨平台 Python 初始化/预检脚本，支持重复运行且不覆盖自定义模型配置）：

```bash
python3 packaging/personal/init-personal-workspace.py --root-dir .
```

## 一条命令开箱即用（自动拉起本地守护进程）

将 `zen` 与 `zen-personal` 置于同一目录（或加入 `PATH`）后，直接运行 `zen` 或 `zen ask "你好"`：

- 若未显式指定远端 `--endpoint`，`zen` 会自动探测本地回环端口，按需初始化 `.zen-agent/`（含无 Docker 本地原生受控沙箱与监督审批默认配置）并带并发锁拉起 `zen-personal serve`。
- 可通过 `zen daemon status` / `zen daemon start` / `zen daemon stop` 管理本地守护进程生命周期；设置 `ZEN_AGENT_NO_AUTO_LAUNCH=1` 可关闭自动拉起。
- 在交互式 `zen chat --plain` 中可使用 `/model [name]` 与 `/profile [id]` 快捷切换模型与 Provider Profile。

## 跨平台发行包打包

使用纯标准库 Python 脚本打包 Linux / macOS（`.tar.gz`）或 Windows（`.zip`）发行归档（含 `manifest.json` 与 `SHA256SUMS.txt`）：

```bash
python3 packaging/personal/build-release-bundle.py \
  --bin-dir target/release \
  --out-dir dist \
  --version 0.25.0
```
