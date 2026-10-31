# ZenKB M4 工程验证与交接

2026-11-01，依用户授权在既有主工作区顺序实施，无子代理，无推送或发布。此前 M4-01–10 的最后实现提交为 `fd47a0f8176c9f5cbc19eefc45b0300683da276a`；本次额外整理两个既有内存文件的格式，没有改变逻辑。

## 已执行验证

ZenKB 仓库 `docs/validation/v1.0/M4/runs/engineering-04` 的 15 个命令均退出 0。Zen domain/ports 745、adapters 98、app 96、service 56、MCP trust 2、CLI 4、受影响知识单元 7、既有内存可靠性 12 项通过，分别保留实际日志；这些集合有重复覆盖，不相加为唯一测试总数。普通真实测试 6 ignored，未计入 passed。KB 全量 331 项通过，公开契约导出检查通过。

Windows 上原始 `cargo fmt --all -- --check` 超出参数长度限制。KB 的 `ops/check_zen_format.py` 仅对此明确错误改用同一 rustfmt 分批检查 Cargo 声明的全部 785 个入口及模块；检查通过，原始失败和等效命令均保留。

最终真实联调为 KB `docs/validation/v1.0/M4/runs/e2e-09`，专用 `zenkb_product` 六项实际执行，6 passed / 0 failed / 0 ignored，退出 0。自动链包含 3 个独立 service/session 各一次 500ms 尝试；原生 search/fetch、guard、模型回注、usage、撤权/轮换、停服、移除/重接/换实例及停止 Zen 后通用客户端均通过。生成模型为脚本，其他 service/session/runtime 和 KB API/Worker 均真实执行。两个 KB 数据独立，公开元数据/索引/签名键摘要在独立客户端闭环前后相同，全部自有进程停止。

## 未关闭的限制

原始冷模型请求均为 deadline_ms=500，最终两次返回 504，墙钟 0.782/0.766s。测试单独显式预热后再检查 Zen 功能。热态 e2e-08 的自动检索也曾超时，保留 5 passed / 1 failed，不能用 e2e-09 成功抹去。阶段诊断测得 Zen 授权和客户端准备各不足 1ms，查询返回前约 368–420ms，主要耗时在 KB 能力检查和查询；临时探针已恢复到原源码字节。没有放宽预算、缓存授权/能力或改变模型来调整结果；时延稳定性未合格。

证据绑定两仓 HEAD、工作区差异和逐文件 SHA、实际 wheel 与模型。历史失败、ignored/not_run 均单列，完整详情和只读封存入口由 KB `docs/validation/v1.0/M4/verification.md` 提供。本记录不等于检索质量、外部生成模型或其他平台验收。

M3 质量仍为 NO_GO_M3_QUALITY，正式 M4/v1.0 保持 HOLD_M3_QUALITY；Zen v0.22.3 整体资格不由本次集成测试升级。下一阶段接入说明见 `docs/zenkb-integration.md`，后续性能/跨平台与完整发布验证仍需分别处理。
