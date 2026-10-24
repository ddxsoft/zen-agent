# 通用手机接入 R3 交接

2026-10-24。本计划10项顺序实施完成，主工作区、无子代理、无推送/发布。Z通用能力在Linux集成画像EngineeringVerified；真实身份提供方尚未联调，G3此部分PartialVerified，Accepted待责任人登记。部署为单成员单实例，不引入多租户平台。

范围`25368f63fccef9eb8290c3ba31525bc4a7698b52` → `b5f51c4d3623e595adc90ac4e2dd77ef99f30ce0`（产品源码），本交接提交仅文档。跨仓库实际证据、各提交/锁/平台/镜像ID以[Y验收](../../../yunqi-app/docs/acceptance/v1.0-r3-result.md)与[组件清单](../../../yunqi-app/docs/releases/v1.0-r3-components.json)为准。

## 装配和边界

`zen-agent-http`是小型Axum适配层；domain/ports持通用OwnerKey/绑定/收据/快照/接入状态，adapters实现固定HTTPS JWKS、RS256、Schema与SQLite，app持用例。Y只提供领域合同/绑定/部署，无Y生产crate、算法、规则、历法或业务表进入Z。

ControlPlaneGrpc现有ZenAgentApp由ServiceComposition同时交给HTTP、gRPC、SSE与监督器；MCP策略、目录和executor共享。profile内核独占锁先于迁移/runtime创建。mobile_http默认None/disabled；开启后先核对成员、真实MCP目录及可信Schema，再开放boolean ready。

JWT固定HTTPS issuer/JWKS、audience/sub/instance、RS256、at+jwt、exp/iat/nbf、30s余量；无URL令牌/客户端身份/转发头授权。每实例只配置一个成员；每个资源仍按issuer+sub+instance授权，UUID不是权限。JWKS3s连接/5s总计、64KiB、300s缓存、未知kid10s限频，禁止重定向；过期缓存失败关闭。停用文件/订阅/后台最长约1s复查。

绑定来自本地受信合同根，固定digest、工具/server、输入/输出Schema、通用JSON Pointer版本断言；不从模型选择地址/凭据/根目录。同步ReadonlyDispatcher复用ToolService注册/策略/executor步骤，无模型/Task/Turn；Agent已绑定工具也经同一结果准入。MCP isError、结构化/text一致、完整字节、executor状态、Schema/版本全部通过才是可信结果。

成功收据持久提交后返回200/result_id；本人source_result_id显式保存不可变snapshot。access.sqlite3独立于state.sqlite3，schema1、WAL/FULL/FK、busy5s、pool4，四业务表加私有cursor metadata。正文24h、元数据7d、60s清理最多100条，snapshot复制完整正文，不依赖临时收据存活。

消息持久claim后协调core受理，服务监督器在HTTP等待者之前持有所有权；跨库不假设原子。每session1/实例2，202仅持久受理。公开最终消息从既有runtime的真实AssistantTurnCompleted及UUID投影；history用户文本保持原提交，不把拼装上下文冒充原文。

取消请求与实际结束分开；真实核心取消终态与该task raw工作结束前不释放占用。Unbounded取消继续轮询同一个已启动future直至结束并丢弃结果，不重试或后续工具。重启未完成interrupted/blocked、不自动重放；本机操作者声明才能解除未确认的旧执行封锁。

SSE每成员2连接/256事件/64KiB/15s心跳、内存有界，仅实时白名单；不支持Last-Event-ID持久回放。断线查messages/turn恢复，已确认终态不能被旧事件覆盖；完整答案兼容delta不冒充live delta。

SIGINT/SIGTERM先撤ready/关准入/SSE，真实取消+30s drain，事务封锁不确定记录，再有界关闭监督器/MCP/pool并释放profile锁。实际容器SIGTERM exit0/10.276s，Compose60s；kill重启保守interrupted，不能假称外部进程必然已停。

## 操作者入口与复验

本机`approve-readonly-http-mcp --profile-dir PATH --server-id ID`持同一锁，仅批准已配置启用且已绑定的只读HTTP来源，复用typed trust store；没有HTTP批准API或启动时隐式信任。`confirm-remote-stop --profile-dir PATH --turn-id ID --reason TEXT`同样要求独占锁，不创建runtime/模型；只是操作者声明，必须先独立确认实际外部工作结束。

[Y最小启动](../../../yunqi-app/deploy/r3/README.md)与[合同](../../../yunqi-app/contracts/mobile/openapi.yaml)。Host/Origin钉住受信HTTPS公开地址，MCP无手机host端口，管理gRPC仅loopback。示例TLS/JWKS/脚本模型仅显式integration profile；真实IdP/付费模型/Android与资料备份恢复留R4。

必要检查：fmt exit0、locked HTTP/service cargo check exit0（既有sandbox/docker3警告）；Task6相关116、Task7最终必要35、Task8服务157个唯一用例绿灯、最终HTTP互操作6、本机批准1。依用户要求复用未变目标的有效日志，仅修失败/受影响用例，不宣称最后重新全跑157/135或整个Rust工作区。手机目标共13个唯一用例（2个纯配置/合同、9个原实际栈加代理2个定向回归）、22项环境检查及124次预算测量由Y记录；默认skip不是实际链证据。

## 审查与交接限制

单轮作者自审覆盖完整Z/Y范围及计划五项Review Focus：身份/资源、Schema/精度、跨库/并发、取消/断开/关闭、重启/慢SSE/停MCP。发现代理413缺合同字段，已2项真实HTTPS RED→GREEN；无未解决Critical/Important。作者自审弱于独立审评，不冒称外部复核。

延后Minor：SSE近期Turn缓存20项，若新受理与满页读取竞态可关闭该连接，客户端按已冻结查询/重连语义恢复；可后续改缓存淘汰。真实IdP签发/撤销及手机登录未验证，付费模型基线、设备、真实资料备份恢复仍是R4门槛。G2/G3责任人签收独立待办，未自动开始R4。
