# MCP 修复验证记录

日期：2026-10-05。工作区：`E:\taiyi-soft\zen-agent`，分支 `master`，基线 `9c76ab43739567fd379bdf655799bdf3edd2f3d2`。用户批准方案并要求主工作区单人顺序执行；没有创建分支、worktree 或子代理，没有升级版本或发布。

## 证据等级

| 层次 | 当前证据 | 边界 |
| --- | --- | --- |
| 参数、协议、限额、授权状态 | 永久失败反例及回归 | 验证本地实现和接口契约 |
| HTTP / SSE 网络 | 本地真实 TCP 服务器，严格握手、持续流、Bearer header | 不是第三方线上兼容性认证 |
| stdio | 实际服务 gRPC 会话 → scoped once 审批 → coordinator → Docker → MCP 握手、目录、call、断开；模拟边界回归与实际 init 契约 | Windows host / Linux 容器的开发实测，不是跨平台发行认证 |
| 受保护 token | 原生 Windows keyring 跨实例恢复、删除测试条目 | 未验证 Linux/macOS 原生凭据库 |
| 发行 | `release_ready=false` | 不把 focused tests 作为发行批准 |

## 整体验证

| 检查范围 | 结果 | 日志 |
| --- | --- | --- |
| adapters lib + 16 个 MCP/OAuth/SQLite 集成套件 | 165 passed，0 failed，1 ignored | `adapters-final.log` |
| app lib + 授权、operator、资源、策略、目录、会话六套件 | 350 passed，0 failed，2 ignored | `app-final.log` |
| llm-bridge 参数与 OpenAI/Anthropic parity | 8 passed，0 failed | `models.log` |
| 旧模型入口的 OpenAI/Anthropic 兼容参数 | 21 passed，0 failed | `legacy-models.log` |
| domain lib + Schema/授权/目录等集成 | 42 passed，0 failed | `domain.log`、`domain-integration.log` |
| CLI 参数及帮助快照 | 9 passed，0 failed，1 ignored（生成快照工具） | `cli-final.log` |
| 原生 Windows keyring 重建、恢复、删除 | 1 passed，0 failed（显式运行 ignored 用例） | `keyring-final.log` |
| service / CLI | cargo check 通过 | `service-cli-final.log` |
| 本轮全部 Rust 变更（67 文件） | 逐文件 rustfmt 通过；diff whitespace 通过；实测脚本语法通过 | `format-final.log` |
| 新 Docker MCP 产品实测 | 1 passed，0 failed，10.12 秒；实际 call、隔离、断开、残留为 0 | `docker-live-6/product.log`、`docker-live-6/evidence.json` |
| 实测所在 service 套件的非 live 契约 | 3 passed，0 failed；2 个 live 用例默认 ignored，其中本轮 MCP 用例已显式执行 | `service-live-support-final.log` |

原始运行日志位于不提交的 `target/mcp-reliability-validation/`。历史阶段计数和修复前 155 passed 不累加到最终计数。默认 ignored 的原生 keyring 测试已另行执行；app 的两个 Docker live 测试属于旧版通用沙箱资格矩阵，不能替代本轮 MCP 产品实测。

## 自审追加修复

1. executor 的远端结果虽已截断，外层 metadata / JSON 转义仍可能突破服务器预算。失败反例为 96 字节预算返回 380 字节；最终封装再次按实际字节限制，isError 仍为失败。
2. production OAuth pool 的公共 metadata 曾固定为 setup_needed。现在只读当前启用、信任、绑定、授权及 expiry，授权后显示 configured，撤销后取消 configured；读取计数测试确认状态展示不访问保护后端。取 token 后再次复查全部公共准入条件。
3. tools/list 与 resources/list 曾给缺失必需字段补默认值。现在拒绝缺 name、URI、inputSchema 或类型不合法的 descriptor；超限 Schema 在字符串解析前拒绝。
4. 旧 pending 授权 job 不应表示新配置正在授权。补测已复现，按 config digest 过滤。
5. stdio 只读工具的通用 normalizer 后端曾为 Mcp。会话投影明确改为 McpStdio，后端断言防止调用退回 context-free client；握手、跨读取残帧、真实 call、取消和租期到期继续走受控 bridge。
6. 非布尔 isError 曾被解释为 false。现在拒绝非对象工具结果和字符串、数字、null 的错误标记，永久反例已通过。
7. CLI 帮助快照补上 connect/disconnect；同时修正原有 skill 快照遗漏的三个既有命令，未改 skill 功能。

Docker 实测准备过程没有作为通过证据：重复设置已属于当前用户的目录所有者失败，改用项目既有的私有 DACL 设置与核验；首版 MCP fixture 误要求 HTTP 版本 `2025-06-18`，stdio 按设计发送 `2024-11-05` 时被夹具拒绝，已修正夹具。调试测试仅优化 sha2 依赖以降低重复文件摘要计算开销，保留全部生产身份校验，实测使用明确的 60 秒请求预算。跨会话与断开后的调用必须返回精确的策略拒绝，不能把连接错误冒充隔离通过。中断首轮测试留下的停止容器，经 mounts 确认属于本轮隔离目录后已单独清理。

## Docker 产品实测

最终实测通过服务正常配置和 gRPC 会话入口，使用生产 SQLite 审批存储及 Docker runtime；未注入 scripted runtime 或测试 authority。服务器配置精确放行 `search_docs`，夹具同时声明写工具，实际调用返回 `MCP_DOCKER_ACTUAL_CALL`，会话诊断记录 `mcp_tool_execution_result`。跨会话调用、断开后调用返回精确策略拒绝；服务关闭后的 `io.zen-agent.schema=v0.20.0-m2` 容器数为零。

环境为 Windows host、Docker Engine 28.0.4、linux/amd64 scratch 镜像；本轮 sandbox-init 交叉编译后本地构建，无镜像发布。镜像：`agentos/zen-agent-mcp-live@sha256:617c51dd5d4cdffe88015284539890fa0dda2fbf4ed2d0c665fcbc87c36239ce`。开发证据摘要见 [evidence/mcp-stdio-docker-development.json](evidence/mcp-stdio-docker-development.json)，原始日志留在 target。证据记录当前源文件摘要及工作区有变更的事实，不声明受保护构建或 clean-candidate 发行资格。

## 实施差异与未验证事项

- stdio 连接和断开复用已有 submit prompt / scoped approval 入口，没有新增绕过 app 的 RPC。server-owned 描述符只接受已验证 workload bundle；不自动打包 runtime_kind/script_entrypoint，不运行宿主 PATH 命令。
- stdio 当前固定 `linux/amd64`、只读快照、无网络、300 秒租期；其他平台与需要网络的 bundle 不在此轮支持范围。
- Windows `cargo fmt --all` 因命令长度限制失败（os error 206）；改对所有本轮变更 Rust 文件逐文件 rustfmt 校验，避免把环境失败当格式通过。
- 早期 Docker daemon 不可连接；继续执行时 Docker Engine 28.0.4 已可连接。最终真实 MCP 服务会话实测已通过。
- 按用户“不用子代理”要求进行单人自审，未声称获得独立代理复审。
- 一次自动审批复核因账户用量限制未完成，操作未执行；用户要求继续后已核对文件状态并补上漏执行的操作。

## 模块优缺点评估

| 优点 | 当前限制 |
| --- | --- |
| 分层清楚，传输共享协议、分页和限额验证 | 客户端只承诺列明的 MCP 版本与能力 |
| 完整 Schema 可进入三类模型请求 | 不校验全部 JSON Schema 语义，不获取远端 `$ref` |
| OAuth 动态绑定、保护存储和并发刷新 | 需要预先注册，未实现动态注册和后台刷新 |
| stdio 使用一次性审批与 Docker coordinator，真实产品闭环已验证 | bundle 准备较重，只支持已验证的 Linux bundle，固定无网络与 300 秒租期 |
| 错误、撤销、取消及目录失败均可追踪 | 生产调用路径较长，后续改动须维护边界回归 |
