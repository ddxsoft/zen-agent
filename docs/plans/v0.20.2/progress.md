# MCP v0.20.2 修复进度

基线：`9c76ab43739567fd379bdf655799bdf3edd2f3d2`，master，`0.20.0-alpha.1`。设计已获用户批准；用户要求当前主工作区单人顺序执行。

| 顺序 | 任务 | 状态 | 验证 |
| --- | --- | --- | --- |
| 1 | Schema / 只读准入 | 完成 | RED: 新 Schema / HTTP attest 各 1 失败；GREEN: 目录 5、OpenAI 11、Anthropic 10、投影 5、快照 3、bridge 2，合计 36 通过 |
| 2 | 共用协议 / 结果预算 | 完成 | RED: 无效 RPC / 最终限额 / isError 各失败；GREEN: lifecycle 1、protocol 4、stdio 9、executor 9、ports 3，合计 26 通过 |
| 3 | Streamable HTTP | 完成 | RED: 严格互通 3 失败、取消恢复 1 失败；GREEN: interop 4、HTTP 6、router 2、operator 36、resource 2、session routing 3；共用 parser/分页及 adapter lib 50 通过 |
| 4 | legacy SSE | 完成 | RED: 标准持续 GET 超时失败；GREEN: SSE 7、HTTP 6、HTTP interop 4、router 2；service cargo check 通过 |
| 5 | OAuth 生命周期 | 完成 | RED: PKCE 长度、refresh 保留、真实过期、并发刷新、失上下文、撤销 pending；GREEN: app 授权 20、operator 36、OAuth HTTP 8、token 3、SQLite 10、expiry 1 |
| 6 | OAuth 生产装配 | 完成 | RED: 默认授权头缺失 / SSE OAuth 被拒绝；GREEN: config 26、credential 6、token 3、原生 Windows keyring 1、service check |
| 7 | stdio 会话闭环 | 完成 | RED: 通知残帧、伪造启动上下文失败；GREEN: bridge 22、stdio 10、init 16；最终 app 350 通过；实际服务审批 → Docker MCP 握手/list/call/隔离/断开通过，容器残留 0 |
| 8 | 回归 / 操作指南 | 完成 | adapters 165、app 350、模型 29、domain 42、CLI 9、原生 keyring 1、Docker 产品闭环 1 通过；service/CLI check、67 Rust 文件格式及脚本语法通过；自审修复及证据/操作指南已记录 |

开发修复的 8 项任务已完成。发行状态：release_ready=false；未升级版本、打标签或发布。Windows 原生凭据库重建恢复已通过并清理测试条目；Docker Engine 28.0.4 的实际服务 MCP 产品闭环已通过。完整最终结果及限制见 [validation.md](validation.md)，使用流程见 [operator-guide.md](operator-guide.md)。

最终代码收尾提交：`97b681d6`（可靠性边界补修及 Docker 产品回归）。前序阶段提交从 `f30bbb3f` 到 `19698558`；均直接在当前 master 主工作区完成。

Task 1 自审：完整 Schema 通过三个模型入口；旧数据缺 raw_json_schema 仍反序列化；超限 / 无效 Schema 拒绝；持久目录按字节拒绝超限而不截断 JSON；精确白名单与信任门禁保留。`cargo fmt --all` 因 Windows os error 206 命令过长失败，已改逐文件 rustfmt 并通过 diff whitespace 检查。

Task 2 自审：共同初始化 / 协商验证与 stdio 回复校验共用；RPC 错误不暴露远端 error 文本；UTF-8 / 转义 JSON 截断将信封计入预算，小于最小信封返回稳定错误；isError 在有界结果之外保留，工具执行返回失败。旧测试的“超限但 truncated 即通过”断言已去除。

Task 3 自审：完整握手 / 通知 / session 与版本头；JSON 和 CRLF 分块 SSE；只声明 tools 的服务器不会收到 resources/list；完整两页，重复 cursor / 错误 ID / 未知版本拒绝；单服务器独立超时；增量限额在 EOF 前拒绝；取消握手后不能使用工具且可重新初始化；显式 DELETE，405 允许。受影响 app 资源夹具使用 128 字节真实预算并严格检查输出长度。

Task 4 自审：每服务器独立 GET 接收任务，不等待 EOF；POST 只发送并接受 202；握手、关联请求、通知、完整分页使用共用验证；分块 LF/CRLF 与 UTF-8 parser；待回复表有界、取消及超时清理、close 中止接收任务；同源 endpoint 且禁重定向；GET/POST 均取当前凭据。测试保持 GET 不断开，空闲超过 request_timeout 后仍成功；撤销环境凭据后未发送 POST；跨源 endpoint 不发送。生产 service SSE 接入精确 header_bindings 和 CredentialPool，后续 Task 6 继续接 OAuth 持久令牌。

Task 5 自审：32 字节 CSPRNG / S256；provider expiry 原样持久化，拒绝非正 / 溢出 lifetime；无新 refresh 保留旧值；绑定锁内复查实现并发合并，撤销与授权完成共用锁；撤销同时失效 pending，配置 / 信任变更在 token 写入前复查；失 token / pending 上下文不能伪装已授权；暂时失败保留 token，invalid_grant 删除并撤销；设备上下文有界并在终态删除。检查入口记录 blocked，工具 / 资源入口阻止发送。

Task 6 自审：service 采用 production 系统凭据库，无内存回退；OAuth 默认独占 Authorization Bearer 绑定，显式冲突拒绝；HTTP/SSE 共享动态 pool，每次读取当前 metadata/config/信任/启用状态/授权/expiry，并在受保护 token 读取后复查授权。测试 pool 在授权前创建、授权后真实 HTTP 握手携带 Bearer、重建 pool 可解析、配置漂移和信任撤销拒绝、授权撤销后无新请求。原生 keyring 唯一测试条目跨实例恢复通过且已删除。

Task 7 自审：CLI connect/disconnect 经现有会话 prompt 入口和一次性 scoped authority；配置、信任、bundle 快照与审批 digest 绑定，续执行复查。启动上下文逐项匹配已批准工作区 / 会话 / 服务器。完整 initialize → initialized/ping → list 后才发布本会话目录，真实 tools/call 返回执行结果；idless 通知和跨读取残帧有界保留。仅精确白名单及有效只读工具可见。取消、配置 / 信任漂移、显式断开、服务关闭及租期监督走 coordinator 终止，旧清理任务不能关闭新连接；持久目录本身不授予执行权。底层 init 完整行及时返回测试继续空输入读取，保留完整回复与 stderr，不重发命令。

Task 7 范围限制：生产描述符仅接受工作区内、已有 manifest 和摘要校验的 linux/amd64 workload bundle；PATH 上的 node/python、只有 runtime_kind/script_entrypoint 的配置返回 `mcp.stdio.bundle_setup_needed`。本次没有自动打包运行时或 host fallback。早期 Docker 不可用，继续执行后已完成实际产品实测；发行门禁保持 false。

Task 8 自审与收尾：修复外层 JSON 包装突破输出预算、OAuth 公共状态误报 setup_needed、目录必需字段默认补齐、旧配置 pending job 污染当前状态、stdio 工具后端误路由、非布尔 isError 被解释为成功。CLI 新命令参数和帮助快照通过；真实产品测试使用标准服务和 once 审批，无 scripted authority，检查精确策略拒绝及容器清理。原始日志保留在 target，开发实测摘要已归档。
