# M1-T4.1：桥接入口认证与 Team 身份边界

执行起点 `026f36c77fa8cc641f9978d356b82a74779864d3`。主工作区master，顺序执行，无子代理/worktree；只做核心测试，本地提交，不推送远端。跨日期执行于2026-11-18至19，命令记录以UTC为准。

## RED → GREEN

`t41-red-01` 实际编译并执行3个新增行为测试，**0 PASS / 3 FAIL**：

- Team外层仅对ForwardFeishuCallback识别桥接，两个提交方法的正确桥接头被当作缺少用户token。
- 真实gRPC下，回调重复头被接纳；两个提交入口对缺失/错误/重复头均接纳并进入业务。
- 处理器缺少独立gateway限制；带TeamIngress的处理器在缺外层保护时实际返回GatewayReply，证明不能只靠路径allowlist保护业务。

补充测试覆盖实际TeamGrpcLayer与真实处理器组合、三个方法的凭据矩阵和同一client对象的轮换、实际SQLite ingress diagnostic落库、Team无provider时拒绝、伪造external_user_id/adapter、无本地session副作用、本地用户gateway行为、用户token迁移门禁。使用合成profile/数据库、随机env引用和固定测试凭据，不读取用户token或真实服务数据。

| 命令ID | 结果 | 覆盖 |
|---|---|---|
| t41-service-green-01 | 3 PASS / 0 FAIL / 0 ignored | Team auth核心1、真实gRPC/处理器/客户端集成2 |
| t41-channeld-green-01 | 1 PASS / 0 FAIL / 0 ignored | 必须配置凭据、逐次解析轮换、单个sensitive头、无authorization头及Debug/错误摘要脱敏 |
| t41-client-contract-01 | 1 PASS / 0 FAIL | 旧helper名称契约在新增行为保护后同步，用户helper实现不变 |
| t41-feishu-core-03 | 1 PASS / 0 FAIL | 真实gRPC→回调→SQLite→服务端ticker投递SENT；外部Feishu HTTP使用既有Scripted fixture |

共6项核心及直接相关用例通过，没有重跑已通过项，不运行service/app/workspace全量回归。两个补充命令最初自动审批审核超时两次，均未执行；随后使用现有沙箱权限顺利运行。后续离线定向cargo优先现有权限，不把审核超时当作产品RED或安全拒绝。

既有Feishu用例的`t41-feishu-core-01`失败于fixture初始化：RuntimeTestBuilder把已安装v0.20 fenced authority的配置目录当普通SQLite文件，报526。改用fenced store与正式RuntimeBuilder后，`02`暴露了live ticker运行时再初始化第二个app的schema写锁竞争（code5）。将fixture初始化前移至ticker启动前，`03`通过；没有更改业务超时、放宽投递断言或绕过authority。共享fixture影响同文件另一用例的编译，但按核心约束未运行那个streaming变体，不计PASS。

## 实现与权限裁决

Channeld三方法统一从channel_bridge_secret_ref读取凭据，每次RPC重新解析，构造恰好一个标记sensitive的x-zen-channel-bridge；未配置/不可用时拒绝，不查询用户token。client的submit_ingress_with_service_client新增必传MetadataMap，唯一调用者同批迁移。用户token helper submit_ingress_with_client的签名和实现保持。

共享服务校验器拒绝缺失、错误、重复header及无效配置，保留哈希后逐字节比较；错误不回显值。Team外层只对三个明确RPC识别桥接身份，不生成ActorContext。两个新增路由没有桥接头时继续原用户认证/迁移门禁；合成有效用户token的WhoAmI成功，而ListChannels和两个未迁移用户提交路径仍team.migration_required。

处理器再次认证桥接，随后才使用消息字段和调用业务；检查真实channel配置，拒绝gateway adapter、未知adapter和非Feishu的回调adapter。携带桥接头的SubmitIngress只能为channel。本地用户不带桥接头的既有gateway路径保留并有实际成功用例；不能把桥接限制错误扩展成用户CLI路径的行为变化。

**Team裁决：** 现有ExternalIdentity明确不是认证证明，app的Team普通渠道直投已有team.channel.verified_callback_required。不能把有效bridge secret或请求中的external_user_id当作某个Team用户的认证；因此两个普通Team直投方法完成transport认证后仍明确拒绝，不启用原始消息字段→用户的旁路。无provider配置的Team回调在处理器拒绝，避免退回个人local_single_user。可用的Team Feishu入口仍是已验证的原始回调：原有签名/重放/tenant/app校验→已登记启用身份→canonical actor/session映射和执行时复验均保留。Team profile在RuntimeBuilder启动时通过configure_feishu_channel安装真实channel配置，新增adapter检查不依赖第一次业务请求去创建它。

这保留既有Team支持范围；没有新增通用邮件身份认证或承诺原始Team直投可用。未来若支持其他经过验证的来源，必须先定义独立来源证明和服务端绑定契约，不能仅放宽该拒绝。本包也不声称已完成T4.2循环、T4.3幂等/游标或T4.4真实进程验收。

## 装配、影响与回退

10个Rust文件原子迁移：channeld/client与旧源契约、client/ingress、service共享凭据校验、team_auth路由、grpc根模块的provider配置标记、渠道处理器、两个新增测试文件及旧Feishu测试的fenced fixture。无新依赖、DDL、数据删除或外部消息发送。Team真实映射仍在已有app内部，未向protobuf或模型JSON添加owner/session证明字段。

回退需同时回退客户端metadata必传接口及调用者、服务认证和测试；不得通过取消Team拒绝或恢复匿名渠道写入作为运行时降级。保留现有写入、撤销和原始回调重放防护。

最终t41-format-01检查8个改动leaf Rust文件，exit0；两个大型根模块只保留必要字段/常量/分支/测试模块接线，不整体格式化。8份命令记录的69份源码快照SHA全部匹配，各已通过命令的所有快照与当前源码相同；通过的4个新增用例及客户端契约无需因仅修改旧Feishu fixture而重复。

按requesting-code-review/verification-before-completion清单在主会话自查，遵守用户无子代理要求，不构成独立审查。核对三路allowlist、缺失/重复/轮换与敏感值、两种gateway身份、Team无provider/原始身份字段拒绝、已验证来源映射、既有用户门禁及真实落库，未发现阻断项。

T4.1完成。M1工作包8/16、父任务2/5、全版5/21；下一包T4.2。implementation_complete=false、release_ready=false，T1.2质量矩阵及T4后续真实进程/生产支持出口仍待完成。仅本地提交，不推送远端。
