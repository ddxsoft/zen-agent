# MCP v0.20.2 修复进度

基线：`9c76ab43739567fd379bdf655799bdf3edd2f3d2`，master，`0.20.0-alpha.1`。设计已获用户批准；用户要求当前主工作区单人顺序执行。

| 顺序 | 任务 | 状态 | 验证 |
| --- | --- | --- | --- |
| 1 | Schema / 只读准入 | 完成 | RED: 新 Schema / HTTP attest 各 1 失败；GREEN: 目录 5、OpenAI 11、Anthropic 10、投影 5、快照 3、bridge 2，合计 36 通过 |
| 2 | 共用协议 / 结果预算 | 完成 | RED: 无效 RPC / 最终限额 / isError 各失败；GREEN: lifecycle 1、protocol 4、stdio 9、executor 9、ports 3，合计 26 通过 |
| 3 | Streamable HTTP | 进行中 | 修复前 6 项通过，夹具握手不严格 |
| 4 | legacy SSE | 待执行 | 修复前 5 项通过，夹具 POST 返回消息 |
| 5 | OAuth 生命周期 | 待执行 | 修复前 app 16 项通过，未覆盖自然过期 |
| 6 | OAuth 生产装配 | 待执行 | 修复前 credential 5 项通过，未覆盖 service 装配 |
| 7 | stdio 会话闭环 | 待执行 | 尚无生产 end-to-end 验收 |
| 8 | 回归 / 操作指南 | 待执行 | 修复前 19 套件 155 项，仅作为基线 |

发行状态：release_ready=false。OS 凭据库与 Docker live 验证尚未执行。

Task 1 自审：完整 Schema 通过三个模型入口；旧数据缺 raw_json_schema 仍反序列化；超限 / 无效 Schema 拒绝；持久目录按字节拒绝超限而不截断 JSON；精确白名单与信任门禁保留。`cargo fmt --all` 因 Windows os error 206 命令过长失败，已改逐文件 rustfmt 并通过 diff whitespace 检查。

Task 2 自审：共同初始化 / 协商验证与 stdio 回复校验共用；RPC 错误不暴露远端 error 文本；UTF-8 / 转义 JSON 截断将信封计入预算，小于最小信封返回稳定错误；isError 在有界结果之外保留，工具执行返回失败。旧测试的“超限但 truncated 即通过”断言已去除。
