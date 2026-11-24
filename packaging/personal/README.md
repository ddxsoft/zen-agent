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

启动守护进程后，在新终端运行 `zen` 即可进入交互会话。
