# 应用 crate 拆分设计

`zen-agent-app` 保留运行时构建、适配器装配和公共入口。业务 crate 依赖领域类型与存储端口，装配层在构建运行时时注入实现。

1. 把会话与任务查询、列表投影和对应快照移入 `zen-agent-runtime-query`。现有应用入口直接持有查询服务。复用现有存储端口、审批状态与标题脱敏规则。会话列表继续批量读取事件摘要和首条提示词。
2. 把定时调度、租约心跳、重试、配置和 supervisor 移入 `zen-agent-scheduler`。应用通过现有 worker trait 接入调度。
3. 把提示词规划与回放中的独立逻辑移入 `zen-agent-context`，由应用保留 provider 和运行时流程装配。
4. 删除 `RuntimeCoordinator` 的通用转发层。保留提示词 admission、取消、MCP 会话清理及调度 handoff 的执行顺序。

现有 gRPC 请求、返回与错误映射，以及应用公开方法和持久化结构继续兼容。以查询和调度行为测试、Cargo 依赖图及同一 target 下的增量编译作为验证依据。
