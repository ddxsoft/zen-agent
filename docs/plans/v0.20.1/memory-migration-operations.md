# v0.20.1 记忆数据库升级与恢复

升级前停止访问同一数据库的其他服务进程。迁移入口先完成既有 approval authority fence，再对实际打开的 SQLite 文件执行一致性备份。不要直接复制活动数据库及其 WAL。

普通存量库备份文件与源库位于同一目录；fenced authority 库的备份位于 authority 目录的父目录，避免破坏既有目录白名单。名称含 `.v0201-memory-backup-<UUID>.sqlite3`。Windows 复制源库 DACL 并阻止备份重新继承更宽权限；Unix 使用源库权限。备份创建或完整性校验失败时禁止迁移。新库、内存测试库无需备份。

迁移成功后，可通过只读查询取得备份位置：

```sql
SELECT schema_revision, backup_path
FROM memory_reliability_metadata WHERE singleton = 1;
PRAGMA integrity_check;
PRAGMA foreign_key_check;
```

候选 ID、状态、importance、来源、时间及 accepted memory 关联保留；WORKSPACE 的 v2 去重键包含准确工作区，USER 保持本地单用户全局语义。冲突或非法历史作用域会停止并回滚，不自动合并或删除历史记录。旧 vector digest 留空，后续必须重建；旧 run 不推导会话进度。重复启动不再次迁移。

旧式候选写入因缺少 `duplicate_key_version=2` 被数据库触发器拒绝。未知更高 schema revision 的新连接也被拒绝。请勿用旧二进制访问升级库；该写入保护不能替代服务停机和已有 approval fence。

## 恢复

1. 停止新服务，核验源库与备份的绝对路径，并记录备份 SHA-256。保留升级库用于事后核对。
2. 用 `Get-FileHash -LiteralPath <备份绝对路径> -Algorithm SHA256`（Windows）或 `sha256sum <备份绝对路径>`（Linux）记录校验和；复制后再次比较。对备份执行上述完整性检查；恢复为**独立数据库路径**，避免覆盖升级库。
3. 二进制回退依照既有 approval authority 的恢复规则启动；不得绕过该 fence 或以此恢复旧授权。
4. 备份之后新增或变更的记忆不会自动随二进制回退保留。先记录受影响 ID、数量并人工迁移需要保留的数据。

优先采用已修复程序的 Legacy/kill-switch 策略回退，它继续使用新库。迁移不会改写历史正文，也无法自动恢复曾被 REPLACE 删除的候选。人工恢复应依据迁移前备份或原事件，重新脱敏并验证来源后再审阅；不得批量自动接受。

## 本地迁移演练

真实旧DDL fixture移除 reliability metadata/progress/vector metadata、新列和v2触发器，保留accepted candidate及memory关联。测试验证升级后原ID、状态、importance、关联一致，二次启动不新建备份，独立路径恢复校验和一致，integrity_check=ok且foreign_key_check为空。

fenced演练先将旧文件迁移为受保护authority目录，再升级实际runtime-v0200.sqlite3。备份放在目录外并复制该实际文件的保护权限；不修改approval目录白名单。无效历史数据、迁移中触发器中断、只读连接均拒绝升级并保留旧schema/key。
