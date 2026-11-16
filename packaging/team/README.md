# zen-agent 团队模式单机部署套件（v0.23.1）

本目录提供 10–20 人团队在内网 Linux + Docker + SQLite WAL 节点部署 `zen-agent-service` 的最小标准配置套件，对应 `v0.23.1` **ST06 / S3-T1**。

## 文件清单

- [service.team.example.json](service.team.example.json)：`auth.mode = "team_enforced"` 最小配置模板，已通过 `ServiceProfileConfig::validate_security()` 校验规范。
- [nginx-team.conf.template](nginx-team.conf.template)：内网 HTTPS 反向代理模板，保留原始 `Host` 头（满足 `zen_agent_http::validate_request_headers` 严格 Host/Origin 校验）、支持 100MiB 文件上传并关闭流式缓冲。
- [init-team-node.sh](init-team-node.sh)：Linux 单机目录初始化、密钥 env 模板、`risk-policy.toml` 与 Nginx 配置生成脚本。

## 关键部署约束（必读）

1. **必须 Loopback + TLS 反代**：`zen-agent-service` 强校验 `bind_address` 与 `auth.listen_address` 为环回地址（`127.0.0.1`），且设备登录 CSRF Cookie 携带 `Secure` 属性；必须通过 Nginx HTTPS 暴露给团队成员。
2. **Nginx 必须透传 `$http_host`**：切勿漏配 `proxy_set_header Host $http_host;`。`service.json` 中 `feishu.login.redirect_uri` 的域名/端口必须与 Nginx `server_name` 及用户浏览器访问 URL 完全一致，否则服务端会返回 `403 request_not_permitted`。
3. **飞书开放平台后台配置**：
   - **安全设置 → 重定向 URL**：精确添加 `https://<你的域名>/auth/feishu/callback`；
   - **可选 IM 卡片/事件订阅**：若需要飞书直接接收卡片审批回调，需公网 HTTPS 入口指向 `/webhook/feishu` 并同时启动 `zen-agent-channeld`；仅使用 `/team/` Web 工作台审批时无需开放公网 Webhook。
4. **Session 容器与策略**：
   - 将 [../policies/team-risk-policy.toml](../policies/team-risk-policy.toml) 复制到 `<profile-dir>/risk-policy.toml`；
   - 按 [../session/v0.23/README.md](../session/v0.23/README.md) 构建只读 Session 镜像并填入真实 `sha256` 摘要与 Docker CLI/endpoint 所有者。

## 快速初始化示例

```bash
TEAM_DOMAIN=zen.internal.example \
PROFILE_DIR=/var/lib/zen-agent/team \
WORKSPACE_ROOT=/var/lib/zen-agent/workspaces \
GENERATE_SELF_SIGNED=1 \
bash packaging/team/init-team-node.sh
```

随后按脚本末尾打印的步骤补齐 `service.json` / `team.env`，运行 `team-admin` 注册首个管理员并绑定飞书 `open_id`，确认 `check-team-open-gate` 退出码为 `0` 后启动 `zen-agent-service serve --profile-dir /var/lib/zen-agent/team`。
