# v0.22.2 文档写作与 PDF 交付

日期：2026-10-28。状态：M0–M4 已完成，12/12；OFFLINE_CORE_PASS、PRODUCT_FIXTURE_PASS、DOCUMENT_ENGINE_PASS 均通过。报告投影、实际用量、导出存储、固定 PDF worker、一次审批及封存读取已实现；引擎适配与完整产物验收已实现；持久监督与原审批执行装配已实现；本人 HTTP 和受限二进制交付已实现；配置、启动恢复和共享关闭期限已接通，同候选真实容器、四页视觉检查和恢复关闭资格已通过。基线 f1d5a71dfc429e26bd779af732aec429a6e6a257，实际源码版本 0.20.0-alpha.1，release_ready=false。

## 文档入口

| 文档 | 用途 |
|---|---|
| [正式增量设计](../../architecture/v0.22/v0.22.2/2026-10-28-zen-agent-v0.22.2-document-delivery-design.md) | 唯一范围、合同、预算与兼容权威 |
| [开发里程碑](../../architecture/v0.22/v0.22.2/2026-10-28-zen-agent-v0.22.2-development-milestones.md) | 五阶段、十二任务、依赖和验收出口 |
| [详细实施计划](../../superpowers/plans/2026-10-28-v0.22.2-document-delivery-implementation-plan.md) | 文件责任、接口、反例、执行步骤及精确验证目标 |
| [实际验证记录](2026-10-28-zen-agent-v0.22.2-validation-notes.md) | 当前基线、环境修复、受限引擎实验与逐页检查证据 |
| [操作指南](../../operations/2026-10-28-zen-agent-v0.22.2-document-delivery-guide.md) | 默认关闭、配置/审批/HTTP、错误处理、备份回退 |
| [前序检索状态](../v0.22.1/README.md) | 离线/产品证据与 Tavily 公网资格边界 |
| [手机接入交接](../../acceptance/yunqi-v1.0-r3-handoff.md) | 原通用接入、部署和 R4 边界；后续认证/输出新增以本设计源码基线为准 |

## 本版交付

本人已有资料 → 现有生成/可信校验 → Ready 内容 → 显式 PDF 导出 → 实际 PDF 全页预览 → 本人下载 → 重启后复读。

复用现有冻结上下文、结果准入、输出状态、access.sqlite3、身份与隔离协调器。新增报告投影、引用检查、真实 usage、PDF/PNG 固定引擎、独立导出状态和二进制交付。内容 Ready 和文件 Ready 分开；导出失败不重新生成或覆盖原成功。

第一批只交付单预设、2–4 份选定资料、中文 A4 报告和 PDF。一轮功能开发不同时扩展任意文档解析、OCR、Word、多预设、知识写入或持续编程进程。document.read/export/render 在本批为内部服务操作，不宣称已经注册为模型工具。

## 任务状态

| 任务 | 交付 | 状态 |
|---|---|---|
| M0-T1 | 基线与真实引擎可行性 | 完成 |
| M1-T1 | 报告结构、投影、引用 | 完成 |
| M1-T2 | 实际模型 usage | 完成 |
| M1-T3 | 导出合同、迁移、幂等和配额 | 完成 |
| M2-T1 | 固定 worker 与打包 | 完成 |
| M2-T2 | 审批、隔离与封存读取 | 完成 |
| M2-T3 | 引擎适配与产物验收 | 完成 |
| M3-T1 | 持久任务监督器 | 完成 |
| M3-T2 | HTTP 查询/取消/删除/下载 | 完成 |
| M3-T3 | 配置、readiness、恢复关闭 | 完成 |
| M4-T1 | 标准服务和真实引擎验收 | 完成 |
| M4-T2 | 指南与实际开发收尾 | 完成 |

## 验证状态

- 文档：本轮检查文件路径/相对链接、任务/需求映射、合同示例、状态与预算一致性。
- OFFLINE_CORE_PASS：PASS，同候选定向回归 203 项和审批内部测试 3 项通过，0 失败。
- PRODUCT_FIXTURE_PASS：PASS，标准服务/HTTP/可信校验/SQLite 产品用例 2 项，已包含在 203 项中。
- DOCUMENT_ENGINE_PASS：PASS，显式 runner 发现并执行 1 项，53.28 秒通过；真实 PDF 四页全部查看，原始 runner 状态与视觉记录合并资格。
- M0 已补齐锁定依赖，领域 8 项、应用 13 项、HTTP 1 项、服务 2 项、bridge 3 项旧测试全部通过（共 27 项）。
- M0 固定引擎在受限开发容器生成 3 页中文 PDF/全页 PNG，已逐页检查；此合成实验不等于产品 DOCUMENT_ENGINE_PASS。
- M1-T1 新增领域 5 项、应用投影 7 项测试通过；M1-T2 用量 6 项通过；M1-T3 最终领域 6 项、导出存储 12 项、原数据库 21 项和服务 2 项全部通过。数据库迁移仅在临时测试库执行，未操作用户 profile 或付费请求，完整命令/摘要见实际验证记录。

## 下一执行入口

本轮开发已收尾。验收代码候选 `f60b6e9f928fcfec1d5ed13fc7c3006489880c36`，之后仅更新文档；完整证据位于本机 `target/v0222-document-live-qualified`，摘要及可复跑命令已写入验证记录。8 包 512 目标根格式通过。普通回归中 3 个 ignored 分别是原 Docker live、本版显式 live 和子进程 helper；本版 live 另行真实执行，helper 由两个父测试实际调用。

执行中硬停恢复为 Interrupted/blocked，原审计门禁未确认前不自动解封；历史 Ready 文件持续可读。真实信号资格限 Windows 等待审批与慢下载场景，Linux SIGTERM、运行中 worker 的真实 Ctrl+C 未声明。主工作区保留，无子代理、无 push/tag/发布。

Tavily 公网、R4 真机/真实 IdP 和付费模型验证独立跟踪。按用户于2026-10-29确认的新顺序，优先开发 [v0.22.3 记忆检索与历史证据增强](../v0.22.3/README.md)，长进程与代码诊断顺延至 [v0.22.4 日常编程代理](../v0.22.4/README.md)；本轮版本调整不自动开始开发。
