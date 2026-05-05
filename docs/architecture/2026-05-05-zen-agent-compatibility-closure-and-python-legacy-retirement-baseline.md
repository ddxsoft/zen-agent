# Zen Agent Compatibility Closure And Python Legacy Retirement Baseline

## 目的

冻结 `P5-M4` 已成立的 compatibility/retirement contract，使 `P5-M5` 可以直接围绕 `v0.1` 做发布收口，而不需要重新打开 Hermes 旧路径保留边界。

## P5-M4 已成立范围

- read-only compatibility matrix control-plane
- CLI compatibility inspection command
- `tool:echo` 隐式 alias 退休
- `tool:legacy.echo` 作为显式 approval-gated compatibility bridge 保留
- Hermes 关键旧模块到 Rust 产品面的替换状态被正式矩阵化

## 执行合同

- `zen-agent` 不内嵌 Python runtime
- `v0.1` 不接受未文档化的隐式兼容入口
- 兼容桥必须显式命名、可审计、可迁移
- 发布与运维以 Rust control-plane 为真相源

## 明确延后项

- 自动迁移器
- 多版本兼容测试矩阵
- 对 hermes 仓库做联动自动验证
- 更广泛的 legacy tool / plugin surface 迁移
