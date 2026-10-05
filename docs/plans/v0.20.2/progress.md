# MCP v0.20.2 修复进度

基线：`9c76ab43739567fd379bdf655799bdf3edd2f3d2`，master，`0.20.0-alpha.1`。设计已获用户批准；用户要求当前主工作区单人顺序执行。

| 顺序 | 任务 | 状态 | 验证 |
| --- | --- | --- | --- |
| 1 | Schema / 只读准入 | 待执行 | 修复前目录 4 项通过，但缺少原始 Schema 和 HTTP attest 用例 |
| 2 | 共用协议 / 结果预算 | 待执行 | 修复前协议 2 项、executor 8 项通过 |
| 3 | Streamable HTTP | 待执行 | 修复前 6 项通过，夹具握手不严格 |
| 4 | legacy SSE | 待执行 | 修复前 5 项通过，夹具 POST 返回消息 |
| 5 | OAuth 生命周期 | 待执行 | 修复前 app 16 项通过，未覆盖自然过期 |
| 6 | OAuth 生产装配 | 待执行 | 修复前 credential 5 项通过，未覆盖 service 装配 |
| 7 | stdio 会话闭环 | 待执行 | 尚无生产 end-to-end 验收 |
| 8 | 回归 / 操作指南 | 待执行 | 修复前 19 套件 155 项，仅作为基线 |

发行状态：release_ready=false。OS 凭据库与 Docker live 验证尚未执行。
