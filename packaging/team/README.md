# zen-agent 团队模式单机部署套件（v0.23.1）

本目录提供 10–20 人团队在内网 Linux + Docker + SQLite WAL 节点部署 `zen-agent-service` 的最小标准配置套件，对应 `v0.23.1` **ST06 / S3-T1**。

## 文件清单

- [service.team.example.json](service.team.example.json)：`auth.mode = "team_enforced"` 最小配置模板，已通过 `ServiceProfileConfig::validate_security()` 校验规范。
- [nginx-team.conf.template](nginx-team.conf.template)：内网 HTTPS 反向代理模板，保留原始 `Host` 头（满足 `zen_agent_http::validate_request_headers` 严格 Host/Origin 校验）、支持 100MiB 文件上传并关闭流式缓冲。
- [init-team-node.sh](init-team-node.sh)：Linux 单机目录初始化、密钥 env 模板、`risk-policy.toml` 与 Nginx 配置生成脚本。
- [render-team-config.py](render-team-config.py)：使用 Python 标准库按字段生成 JSON，渲染 Nginx 命名占位符并转义证书路径。
- [verify-live.sh](verify-live.sh)：Linux 实机验证入口；先发现指定测试，再执行 Session 工具、Git 隔离/发布和 HTTP Workspace 的真实 Docker 测试。

## 关键部署约束（必读）

1. **必须 Loopback + TLS 反代**：`zen-agent-service` 强校验 `bind_address` 与 `auth.listen_address` 为环回地址（`127.0.0.1`），且设备登录 CSRF Cookie 携带 `Secure` 属性；必须通过 Nginx HTTPS 暴露给团队成员。
2. **Nginx 必须透传 `$http_host`**：切勿漏配 `proxy_set_header Host $http_host;`。`service.json` 中 `feishu.login.redirect_uri` 的域名/端口必须与 Nginx `server_name` 及用户浏览器访问 URL 完全一致，否则服务端会返回 `403 request_not_permitted`。
3. **飞书开放平台后台配置**：
   - **安全设置 → 重定向 URL**：精确添加 `https://<你的域名>/auth/feishu/callback`；
   - **可选 IM 卡片/事件订阅**：若需要飞书直接接收卡片审批回调，需公网 HTTPS 入口指向 `/webhook/feishu` 并同时启动 `zen-agent-channeld`；仅使用 `/team/` Web 工作台审批时无需开放公网 Webhook。
4. **Session 容器与策略**：
   - 将 [../policies/team-risk-policy.toml](../policies/team-risk-policy.toml) 复制到 `<profile-dir>/risk-policy.toml`；
   - 按 [../session/v0.23/README.md](../session/v0.23/README.md) 构建只读 Session 镜像并填入真实 `sha256` 摘要与 Docker CLI/endpoint 所有者。
   - 镜像元数据必须位于 `<profile-dir>/sandbox-runtime/session-image.json`，由服务账号持有并限制写权限；不要移到 `sandbox-runtime` 外或使用符号链接。
   - 模板 socket 使用 `unix:///run/docker.sock`。在目标节点用 `readlink -f /var/run/docker.sock` 核对真实 socket 路径；若不同，应将 `sandbox.docker.control.endpoint` 改为 `unix://` 加规范绝对路径，并按实际 socket 设置所有者规则。不要填写经过目录符号链接的路径。

## 初始化依赖

需要 Bash、Python **3.9+** 标准库、`base64` 等基础命令；生成自签名证书时还需要 OpenSSL。默认调用 `python3`，可用 `PYTHON=/absolute/path/to/python3` 指定解释器。脚本在创建目录前检查 Python 版本。

`PROFILE_DIR`、`WORKSPACE_ROOT` 应使用绝对路径。目录中的 `&`、空格、引号和反斜杠作为字面值编码；`PROFILE_DIR` 不支持 `$`，因为 Nginx 证书路径会将其解释为变量，脚本会在创建文件前拒绝。监听端口按独立 JSON 字段设置，不会被后续替换覆盖。重复执行会保留已有 `service.json`，因此升级已有节点时仍需手动迁移上述元数据与 socket 设置。

## 快速初始化示例

```bash
TEAM_DOMAIN=zen.internal.example \
PROFILE_DIR=/var/lib/zen-agent/team \
WORKSPACE_ROOT=/var/lib/zen-agent/workspaces \
GENERATE_SELF_SIGNED=1 \
bash packaging/team/init-team-node.sh
```

随后按脚本末尾打印的步骤补齐 `service.json` / `team.env`，运行 `team-admin` 注册首个管理员并绑定飞书 `open_id`，确认 `check-team-open-gate` 退出码为 `0` 后启动 `zen-agent-service serve --profile-dir /var/lib/zen-agent/team`。

Linux 实机验收前请按[验收报告](../../docs/architecture/v0.23/v0.23.1/2026-11-16-zen-agent-v0.23.1-acceptance-report.md)准备独立测试镜像、两个 profile 环境变量和 HTTPS Git fixture，再运行 `bash packaging/team/verify-live.sh`。`team_auth` 始终使用模拟 Docker 身份，只提供授权与失败关闭验证。

部署工具自身的回归可在有 Bash/Python 的宿主机运行：

```bash
python3 -B -m unittest discover -s packaging/team/tests -v
```

这些回归验证初始化结果和验收入口的控制流程；Linux Docker、Nginx 和飞书仍须在试点节点验证。
