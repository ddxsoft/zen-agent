# Phase E2 Gate #4：同环境冷编译耗时与 Release 二进制体积对照报告

- **记录日期**：2026-11-27
- **对照基线**：
  - **E2 前（E1 基线）**：commit `5875da2f`（通过 `git archive 5875da2f` 导出至独立临时目录）
  - **E2 后（含 P0 + P1 修复）**：当前工作区（基于 `54edd0d8` + P1 修复）
- **测试环境（严格同机同参数）**：
  - OS / Arch：Linux `x86_64`（4 vCPU / 7.5 GiB RAM）
  - Toolchain：`rustc 1.98.1 (48a229cea 2026-09-01)` / `cargo 1.98.1 (797e8a9bc 2026-08-05)`
  - 构建参数：每组冷编译均使用全新空 `CARGO_TARGET_DIR`，统一设置 `CARGO_BUILD_JOBS=3 CARGO_INCREMENTAL=0 cargo build --locked --offline --release`；体积同时记录原始 release 二进制与 `strip` 后体积。

---

## 一、实测对照表

| 发行版与构型 | 阶段 | Crate 数（normal+build） | 冷编译耗时 | 原始体积 | Stripped 体积 | 对比 E1 变化 |
|---|---|---:|---:|---:|---:|---|
| `zen-team` (`default`) | E1 (`5875da2f`) | 572 | 2219.34s（37.0 min） | 87.12 MiB（91,351,224 B） | 65.73 MiB（68,926,168 B） | 基线 |
| `zen-team` (`default`) | **E2（修复后）** | **514** | **1732.15s（28.9 min）** | **76.63 MiB**（80,347,344 B） | **58.08 MiB**（60,901,432 B） | **-58 crates / -22.0% 耗时 / -11.6% stripped 体积** |
| `zen-team` (`--no-default-features`) | **E2（修复后）** | **471** | warm（仅测体积） | **72.33 MiB**（75,844,904 B） | **54.92 MiB**（57,592,624 B） | **-101 crates / -16.4% stripped 体积** |
| `zen-personal` (`default`) | E1 (`5875da2f`) | 572 | 2099.63s（35.0 min） | 87.20 MiB（91,430,680 B） | 65.74 MiB（68,930,776 B） | 基线 |
| `zen-personal` (`default`) | **E2（修复后）** | **568** | **1906.61s（31.8 min）** | **86.50 MiB**（90,705,128 B） | **65.63 MiB**（68,821,048 B） | **-4 crates / -9.2% 耗时 / -0.2% stripped 体积** |

---

## 二、结果解读

1. **`zen-team` 收益显著**：剥离 `desktop-keyring`（`keyring`/`zbus`/`secret-service`）、`zen-agent-http/personal-http` 与 `zen-agent-service` 的 `mobile`/`document_delivery` 后，默认构建净减 **58 个 crate**、冷编译提速 **22.0%**（-487.19s）、stripped 体积缩小 **7.65 MiB（-11.6%）**；关闭 `local-embeddings`（`--no-default-features`）进一步净减至 **471 crate（-101）**、stripped 体积 **54.92 MiB（-16.4%）**。
2. **`zen-personal` 编译期解耦生效**：在保留跨平台 `desktop-keyring` 与默认 `local-embeddings`（以及后续 Track P 新增的 `NativeLocalSandboxRuntime` 等功能）的前提下，通过剥离 `zen-agent-channel-composition`、`zen-agent-http/team-http` 与 `zen-agent-service` 全部 Team HTTP/Web 模块（4,300+ 行与 58.7 KiB 静态资产），冷编译耗时仍较 E1 下降 **9.2%**（-193.02s），体积保持微降。
