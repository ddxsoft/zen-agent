# 个人版审批信任指南（当前行为）

> 对应动画集成文档引用的审批信任说明；`trusted_workspace` 自动批准档尚未发布，本文只描述已落地行为。

## 默认行为

- 个人版默认 `approval.preset = supervised`。
- 个人本地交互会话中，工作区文件写入（`native.fs.write/edit/patch`）首次弹出审批，可选 `Once` 或 `Session`。
- 选择 `Session` 后，同一工具、同一会话/工作区在 TTL 内复用 grant，不再弹窗；`write`/`edit`/`patch` 按工具名各自签发 grant，互不覆盖。
- 通用进程（`native.shell.run`）与 MCP stdio 永远是 `Once`，不复用 remembered approval；`trusted_workspace` 发布前不存在自动批准。
- 团队、远程、频道、调度、ACP 与子代理不继承任何信任。

## 操作

1. 首次写入时选择 `Session`：TUI 审批上下文显示可选作用域（`requested_scope` / `legal_scopes`）与审批请求的到期时间（`expires_at`）；可复用 grant 的实际 TTL 由配置的 `session_grant_ttl_seconds` 决定，界面不单独显示。CLI 用 `zen ops approval approve <approval-request-id> --scope session`，其输出回显 `effective_scope`，不含 TTL。
2. 用 `zen session inspect <session-id>` 查看任务与最近审批状态；当前没有列出或撤销活动 grant 的独立命令。grant 被撤销或失效后，下一次写入重新弹窗。
3. 配置/策略 revision 变化、grant 撤销或 TTL 到期后，旧 grant 不再生效。
4. `zen ops approval remembered` 只列出旧的 remembered approval 记录，不列出会话 grant（`Session` scope）。`zen ops approval revoke-remembered <remembered-approval-id>` 当前并未执行撤销：它会直接返回 `approval.legacy_authority_read_only_v0200`（unsupported），因为 v0.20 权威模型把旧 remembered approval 视为只读历史投影；因此当前也没有列出/撤销会话 grant 的命令。TUI 审批上下文里的 `reusable_expires_at` 是审批请求自带的到期时间（`reusable_scope_summary.expires_at`），不是已签发 grant 的实际 TTL；grant TTL 仍由配置的 `session_grant_ttl_seconds` 决定。

## 未发布能力

`trusted_workspace`（首次写入也免审批）与结构化进程信任仍在设计/计划阶段，未在运行时提供。
