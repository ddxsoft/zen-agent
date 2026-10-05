# MCP 修复后的操作指南

本指南对应当前主工作区的修复代码。`v0.20.2` 是计划标识，程序版本仍为 `0.20.0-alpha.1`。配置、启用状态、信任、授权及会话审批分别检查，完成授权不代表自动获得进程执行权。

## HTTP / legacy SSE

在工作区 `.zen-agent/mcp/` 下添加配置。以下地址和工具名均为示例，请替换为服务商实际信息；手工修改配置后重启服务加载。

```toml
server_id = "docs"
display_name = "Docs"
enabled = true
transport = "http"
endpoint_url = "https://mcp.example.test/mcp"
connect_timeout_secs = 3
request_timeout_secs = 15
tool_execution_timeout_secs = 30
max_response_bytes = 65536
startup_policy = "manual"
read_only = true
allowed_tool_names = ["search_docs"]
allowed_resource_uri_prefixes = ["https://mcp.example.test/resources/"]

[oauth]
issuer = "https://issuer.example.test"
client_id = "zen-agent-cli"
scopes = ["mcp.read"]
grant_policy = "device_authorization"
```

legacy SSE 使用 `transport = "sse"` 及实际 SSE GET 地址。接收连接持续保持，POST 与 GET 共用当前凭据；服务器公布的 POST endpoint 必须同源。

有 `[oauth]` 时自动建立 `Authorization: Bearer` 绑定，不要同时配置另一个 Authorization header。配置中只放公开注册信息；生产 token 存入系统凭据库。API key 配置继续支持 `[[credentials]]` 的环境变量引用及精确 `[[header_bindings]]`。

顺序执行：

```text
zen mcp list
zen mcp inspect docs
zen config external-source-trust upsert --source-kind mcp --source-id mcp.docs --transport http --allow-network-egress --credential-scope mcp --permission read
zen mcp enable docs
zen mcp authorize docs
zen mcp authorization-status docs
zen mcp check docs
```

SSE 的信任参数将 `http` 改为 `sse`。设备授权按返回的验证地址和 user code 完成；PKCE 将配置中的 grant policy 改为 `authorization_code_pkce`，然后使用 `mcp authorize --pkce docs`。CLI 授权流程完成轮询或 loopback 回调，状态查询不执行 token 刷新。

`check` 完成 initialize → 协商 → initialized，再按服务器声明的能力获取目录。工具只在精确白名单、当前信任及授权有效时可见；只有前缀白名单不足以使工具进入模型。远端提供 `readOnlyHint=true`，或操作员通过 `operator_attest_read_only=true` 明确承担缺失 hint 的只读判断。返回 `isError=true` 的工具结果记为失败。

服务在检查、资源读取或工具调用前按真实 expiry 处理刷新。同一绑定的并发刷新合并；临时失败保留现有 token，但阻止请求；`invalid_grant` 撤销并要求重新授权。刷新响应没有新 refresh token 时保留旧值。

## stdio 会话

stdio 仅使用已有 Docker 沙箱和一次性审批。生产描述符要求工作区内有通过 manifest、摘要及 `linux/amd64` ABI 校验的 workload bundle；entry、受控 interpreter 和依赖遵循现有 bundle 格式。不会自动将 PATH 中的 node/python 或单独的 `runtime_kind/script_entrypoint` 配置打包成可执行 authority。

示例配置：

```toml
server_id = "local_docs"
enabled = true
transport = "stdio"
command = "mcp-bundles/local-docs/server"
working_dir = "mcp-bundles/local-docs"
args = ["--stdio"]
read_only = true
allowed_tool_names = ["search_docs"]
request_timeout_secs = 15
tool_execution_timeout_secs = 30
max_response_bytes = 65536
startup_policy = "manual"
```

此路径旁须有有效 `manifest.json`。文件路径与 bundle 内容会进入审批绑定。容器快照只读、网络关闭、连接租期为 300 秒；需要宿主进程、网络访问或自动运行时打包的服务器不在当前实现范围内。

```text
zen config external-source-trust upsert --source-kind mcp --source-id mcp.local_docs --transport stdio --allow-local-process --credential-scope mcp --permission read
zen session create
zen mcp connect local_docs --session-id SESSION_ID
zen ops approval approve APPROVAL_REQUEST_ID --scope once
zen ask --session-id SESSION_ID -m 'tool:mcp.local_docs.search_docs {}'
zen mcp disconnect local_docs --session-id SESSION_ID
```

替换会话和审批 ID；批准前先核对审批展示的命令、文件及工作区。`connect` 通过现有会话提交入口申请 scoped authority，审批完成后才启动、握手并读取目录。连接就绪结果为 `mcp_stdio_connection_ready`，工具执行结果为 `mcp_tool_execution_result`；仅启动进程不会记为工具调用成功。

工具目录和进程只供对应 workspace/session/server 使用，其他会话需要独立审批。断开、取消、超时、握手失败、租期到期、会话中断及服务关闭均终止受控连接。信任或启用状态变化在下一次目录查询或调用前清理连接；服务重启后重新连接审批，持久目录不恢复执行权。

无会话上下文的 `mcp check` 不启动 stdio，仍返回 session context required。

## 故障恢复

| 现象 / 原因码 | 操作 |
| --- | --- |
| `mcp.authorization.required` / revoked / invalid_grant | 重新授权；确认当前注册配置与信任 |
| refresh_required / 暂时刷新失败 | 恢复授权服务后重试原操作；查询状态不会刷新 |
| binding_stale / binding_mismatch | 核对配置和信任变化，重新授权或重新连接审批 |
| 系统凭据库 setup_needed | 修复系统凭据库访问后重新授权；没有内存 token 回退 |
| 旧 pending job / 服务重启丢失授权上下文 | 重新启动授权；旧设备 job 或 PKCE 秘密不作为已授权证据 |
| `mcp.stdio.bundle_setup_needed` | 提供经校验的 Linux workload bundle；PATH 命令不会直接运行 |
| sandbox backend unavailable | 检查 Docker 引擎及项目沙箱准备状态，恢复后重新连接 |
| `mcp.output_budget_too_small` | 提高结果预算至能容纳最小信封；不返回超限的伪成功结果 |
| response_too_large / 无效目录 / 错误 ID | 修复服务器响应或合理调整限额，然后重新 check / connect |

超限结果采用有界 `mcp_output_truncated` JSON，预算包含 UTF-8、转义及外层封装；截断不改变工具失败状态。目录超过 100 页、10,000 项、8 MiB，或重复 cursor 时整次发现失败，不发布部分目录。单个 Schema 上限 16 KiB，不获取远端 `$ref`。

可用 `mcp revoke-authorization SERVER_ID` 撤销 OAuth；`mcp disable SERVER_ID` 禁用服务器。stdio 会话中断可用 `session interrupt SESSION_ID`。

## 验证边界

本机系统凭据库的跨实例恢复已验证。Docker Engine 28.0.4 的实际服务会话已通过一次性审批、MCP 握手/发现/调用、隔离、断开和残留清理，详见 [validation.md](validation.md)。这是 Windows host / Linux 容器的开发实测；发行资格仍为 `release_ready=false`。

开发者可先交叉编译 `packaging/sandbox/v0.20.2/mcp-live-fixture.rs` 为静态 Linux ELF，并提供包含本轮 sandbox-init 的已登记摘要镜像，再运行 `scripts/run-v0.20.2-mcp-stdio-docker-live.ps1`。该 Windows 脚本要求显式提供 Docker CLI、管道服务进程及允许的端点所有者、镜像及身份 manifest、fixture 和新建证据目录。它只在工作区内设置私有测试目录，保留生产准入检查，输出开发证据；不发布镜像或赋予发行资格。
