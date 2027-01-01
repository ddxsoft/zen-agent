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

## 文件写入的审批复用

个人版对 `native.fs.write` / `native.fs.edit` / `native.fs.patch` 支持 Session 级复用审批：

- 第一次写文件时，审批请求默认选择 `session`；也可显式选 `once`。
- 批准 `session` 后，同一 session、同一 workspace 内的后续文件写入不再逐次弹审批；
  grant 受 `session_grant_ttl_seconds` 限制，默认 1 小时，可在 `service.json`
  的 `approval` 块中调整（上限 8 小时）。
- 新 session、换 workspace、grant 过期/撤销、policy revision 变化后会重新审批。
- CLI 可显式批准：

  ```bash
  zen ops approval approve <approval-id> --scope session --note "session grant"
  zen ops approval approve <approval-id> --scope once --note "once only"
  ```

  `--scope exact-rule` 目前不对文件写入开放；`--remember` 已废弃。
- `native.shell.run`、网络、安装、破坏性操作仍然逐次审批；凭据/宿主提权始终拒绝。
- ACP 保持单次 allow/reject，不进入 Session 复用。
- team 模式不启用该复用。

## 跨平台发行包打包

使用纯标准库 Python 脚本打包 Linux / macOS（`.tar.gz`）或 Windows（`.zip`）发行归档（含 `manifest.json` 与 `SHA256SUMS.txt`）：

```bash
python3 packaging/personal/build-release-bundle.py \
  --bin-dir target/release \
  --out-dir dist
```

默认版本为 `0.36.0`。使用同一标签构建三个二进制文件，打包时沿用脚本默认值，归档名为 `zen-personal-0.36.0-<os>-<arch>` 加对应扩展名。
