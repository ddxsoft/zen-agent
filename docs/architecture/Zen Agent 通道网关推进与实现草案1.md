# Zen Agent 通道网关：优化、推进与实现路线图

基于与 Hermes、PilotDeck、OpenHuman 的对比，以及 `zen-agent` 当前代码与 v0.7.6 文档，下面是一份 **在现有架构约束内** 可执行的推进方案——不推翻「Service 拥有 session/task 真相」这一核心，而是补齐 **外围 connector、入站闭环、出站流式、运维体验** 四条线。

---

## 1. 现状评估：Zen 做对了什么、缺什么

### 1.1 已具备（应继续强化，不要重写成 Hermes 式单体）

| 能力         | 现状                                                         | 对比优势                             |
| ------------ | ------------------------------------------------------------ | ------------------------------------ |
| Service 真相 | `SubmitChannelIngress` → binding → task                      | 比 Hermes/PilotDeck 更可审计         |
| 绑定治理     | Identity/Thread binding + `REVIEW_NEEDED` + operator approve | 比 Hermes pairing 更适合企业场景     |
| 出站可靠性   | `EgressEvent` + `DeliveryAttempt` + `tick_channel_delivery`  | Hermes/PilotDeck 无等价 outbox       |
| 飞书 pilot   | callback 验签/解密/去重 + outbound text + transport check    | v0.7.6 已闭环文本链路                |
| 薄 adapter   | `ChannelAdapterPort` 只做 normalize/render                   | 边界清晰，利于多语言 connector       |
| 扩展入口     | `gateway.loopback` + `SubmitGatewayPrompt`                   | 外围进程可接 IM，无需改 core         |
| 可观测       | `ChannelIngressDiagnostic`、reason_code、redaction           | OpenHuman event bus 的「审计向」子集 |

### 1.2 关键短板（对比分析暴露）

| 短板                        | 证据                                                  | 影响                                           |
| --------------------------- | ----------------------------------------------------- | ---------------------------------------------- |
| **无长驻 listener**         | v0.7.6 known limitations：no long-connection receiver | 不能「起一个 daemon 就接 Telegram」            |
| **入站→出站未全自动**       | M2 测试：`feishu_callback` 不 enqueue delivery        | 任务完成后需额外 wiring 才能把回复送回 IM      |
| **出站仅原子文本**          | no rich text/card/streaming                           | IM UX 远弱于 PilotDeck `ImLiveReplyController` |
| **workflow 层空壳**         | `ingress.rs` / `binding.rs` / `delivery.rs` 仅占位    | `channel.rs` 2000+ 行，难维护                  |
| **gateway 与 channel 双轨** | `GatewaySessionBinding` vs `ChannelThreadBinding`     | 外围 connector 易混淆该调哪个 RPC              |
| **无 IM 内控制面**          | 无 slash/approve 数字回复                             | 审批仍依赖 CLI/TUI/gRPC                        |
| **平台面窄**                | 仅 Feishu/Email + loopback                            | 文档已明确 no Telegram/Discord                 |

---

## 2. 设计原则（推进时必须遵守）

这些与现有 baseline 文档一致，**不建议为追 Hermes 而破坏**：

1. **Adapter 不拥有 runtime**：只 normalize/render/transport，不直接调 harness。
2. **Binding 先于 task**：未 approve 的 identity/thread 不得建 task（已有 smoke 保证）。
3. **出站走 outbox**：任何 IM 回复必须经 `DeliveryAttempt`，便于 retry/诊断。
4. **Secret 仅 credential ref**：adapter/service HTTP 层不 log 明文 token。
5. **CLI/TUI 只读 snapshot**：不把 Feishu HTTP 调用下沉到客户端。
6. **渐进扩展**：一个 channel family 一条 milestone，不一次性做 20 平台。

**可借鉴但不照搬：**

- PilotDeck：**Turn 事件流** → 映射为 `WatchSessionEvents` → 分段 egress  
- OpenHuman：**Channel context 块** → 注入 prompt，指导 cron 回投递  
- Hermes：**Pairing 码** → 作为 `REVIEW_NEEDED` 的 UX 变体，而非替换 binding 模型  

---

## 3. 分阶段路线图

```mermaid
gantt
    title Zen Agent 通道网关推进（建议）
    dateFormat YYYY-MM
    section v0.8.3 闭环
    M1 入站出站自动衔接           :2026-05, 3w
    M2 Channel Daemon 骨架        :2026-06, 3w
    section v0.8.4 体验
    M3 流式 egress + context      :2026-06, 4w
    M4 Pairing 轻量 UX            :2026-07, 2w
    section v0.9.0 扩展
    M5 Telegram family pilot      :2026-07, 4w
    M6 统一 Ingress 合同          :2026-08, 3w
```

---

## Phase A — v0.8.3：飞书「入站→Agent→出站」全自动闭环（最高优先级）

**目标**：用户飞书发消息 → 审批通过 → 收到 Agent 文本回复，**无需手动 `tick_channel_delivery` 或二次 RPC**。

### A1. 任务完成 → 自动 queue egress

**现状**：`submit_feishu_callback_ingress` 可 `SubmitPrompt`，但 callback 路径刻意不 enqueue delivery（M2 负向测试）。

**实现**：

1. 在 **task 生命周期**（`task` 进入 `Completed`/`Failed`）增加 hook：  
   - 若 task 带 `ChannelPromptEvidence`（已有 snapshot 字段）  
   - 取 final assistant text → `queue_channel_assistant_response(session_id, body)`  
2. 注册 **后台 tick**：service 内 spawn `channel_delivery_ticker`（类似 cron scheduler），每 N 秒 `tick_feishu_delivery(limit)`。  
3. Feishu callback 路径 **仅负责 ingress**；delivery 统一走 task 完成 hook + ticker。

**涉及文件**（预估）：

- `crates/zen-agent-app/src/app/services/task.rs` 或 task completion workflow  
- `crates/zen-agent-app/src/app/services/channel.rs`（`queue_channel_assistant_response` 已有）  
- `bins/zen-agent-service/src/runtime.rs`（spawn ticker）  
- 新增 smoke：`feishu_callback_end_to_end_replies_text`

**验收**：

```powershell
cargo test -p zen-agent-app --test channel_ingress_smoke feishu -q
cargo test -p zen-agent-app --test channel_delivery_smoke feishu -q
cargo test -p zen-agent-service --test feishu_callback_http_smoke -q
```

### A2. 重构 workflow 模块（降低 `channel.rs` 复杂度）

将 `channel.rs` 中逻辑迁入占位文件：

| 文件                          | 职责                                                    |
| ----------------------------- | ------------------------------------------------------- |
| `workflow/ingress.rs`         | 去重、binding 状态机、构造 `ChannelIngressPromptSubmit` |
| `workflow/binding.rs`         | approve/reject/reset/rebind                             |
| `workflow/delivery.rs`        | queue/tick/retry 策略                                   |
| `workflow/feishu_callback.rs` | 已有，保持薄 orchestration                              |

`ChannelService` 只做 deps 注入与 port 调用 —— 对齐 v0.8.2.5 facade 迁移风格。

### A3. 统一 thread key 构造

新增 **`build_external_thread_key(channel_kind, parts)`**（domain 层单点），替代散落字符串拼接：

```
feishu:{chat_id}
email:{thread_id}
gateway.loopback:{external_thread_id}
```

Hermes 的 `build_session_key`、PilotDeck 的 `SessionMapper` 都强调 **单点真相**；Zen 应在 domain 层补齐。

---

## Phase B — v0.8.4：`zen-agent-channeld` + 传输轮询（长驻 listener 骨架）

**目标**：外围不必手写「收到 webhook 再 gRPC Submit」；官方提供 **thin daemon**，内部仍只调 control-plane。

### B1. 新 binary：`bins/zen-agent-channeld`

```
zen-agent-channeld
  ├─ 连接 zen-agent-service gRPC（本地）
  ├─ Feishu: HTTP webhook 或 long-poll（Phase B 先 webhook，与 service 已有 route 复用）
  ├─ Email: PollChannelTransport 定时 poll → SubmitChannelIngress
  └─ 健康检查 / metrics / 重连
```

**原则**：

- channeld **不** 内嵌 Agent/runtime（区别于 Hermes/PilotDeck 单体）  
- channeld **不** 写 SQLite；只读 service 返回的 binding/status  
- 配置：credential ref + service endpoint（与 v0.7.6 operator guide 一致）

### B2. 扩展 `PollChannelTransport` 生产路径

Email adapter 已有 fixture poll；推进：

1. `tick_channel_transport_delivery` 在 service 内可选启用（config flag）  
2. channeld 仅负责 **拉取原始 payload → gRPC SubmitChannelIngress**  
3. 与 M1 的 task-complete delivery 组合成完整 loop

**借鉴 OpenHuman**：`spawn_supervised_listener` + 指数退避 —— 在 channeld 实现 supervision，不在 service 内长连 IM。

---

## Phase C — v0.8.5：流式出站 + Channel Context（IM UX）

**目标**：利用 v0.7.7 已有 **provider streaming / `WatchSessionEvents`**，把 delta 推到 IM（至少 Feishu 文本 edit）。

### C1. `ChannelStreamDeliveryPort`

新 port（adapters 实现）：

```rust
trait ChannelStreamDeliveryPort {
    async fn send_draft(thread_binding_id, text) -> DraftHandle;
    async fn update_draft(handle, text) -> Result<()>;
    async fn finalize_draft(handle, text) -> Result<()>;
}
```

**流程**：

1. Ingress 建 task 后，订阅 `WatchSessionEvents`（session_id）  
2. `AssistantDelta` → 缓冲 → 节流 → `update_draft`（PilotDeck `ImLiveReplyController` 同款参数：throttle 1–2s、buffer 40–96 字符）  
3. task 完成 → `finalize_draft`；失败 → outbox 降级为单次 `send_text`

**约束**：流式 edit 失败必须 **降级到 atomic send**（OpenHuman/PilotDeck 均有 `edit_disabled` latch）。

### C2. Prompt 注入 `[Channel context]`

在 `PreparedSubmitForSessionInput` 组装时，若存在 `ChannelPromptEvidence`：

```
[Channel context]
channel=feishu.default
reply_target={external_thread_id}
For scheduled delivery use delivery target: feishu.default:{external_thread_id}
```

借鉴 OpenHuman `build_channel_context_block`，解决 cron/scheduler 回投递到 IM 而非 web 的问题（Zen v0.7.4 scheduler 已有 channel delivery gate，缺 model 可见 hint）。

---

## Phase D — v0.8.6：Pairing 轻量 UX（在 binding review 之上）

**目标**：降低 operator 手动 `ApproveChannelBinding` 频率，**不**放弃 audit trail。

| Hermes pairing       | Zen 方案                                                     |
| -------------------- | ------------------------------------------------------------ |
| 8 位码 + CLI approve | `PairingCode` 表 + `BindingDecisionKind::PairingPending`     |
| 用户 DM 收码         | ingress `REVIEW_NEEDED` 时 outbound 发码（经 outbox）        |
| 用户发码             | adapter normalize → `SubmitPairingCode` RPC → auto-approve identity |

Binding decision 仍写库；只是 **Observed → Active** 的路径多一条用户自助分支。

---

## Phase E — v0.9.0：第二 channel family（建议 Telegram，而非同时开 5 个）

文档 handoff 列出 DingTalk/WeCom/Slack/Telegram；**建议 Telegram 优先**：

- Bot API 简单、与 Feishu 同为 bot_token 模式  
- 可复用 M1–C 全部 pipeline  
- `ChannelKind::Telegram` + `telegram.default` seed + callback/long-poll adapter  

**每个新 family 固定四件套**（复制 v0.7.6 Feishu checklist）：

1. M1：config + credential + readiness reason codes  
2. M2：inbound normalize + dedupe + binding  
3. M3：outbound text + transport check + delivery diagnostics  
4. M4：release closure + known limitations  

**不要**在 M5 之前做 multi-channel router/marketplace（v0.7.6 已明确 non-goal）。

---

## Phase F — v0.9.1：统一 Ingress 合同（gateway ⊕ channel）

**问题**：外围 connector 困惑 `SubmitGatewayPrompt` vs `SubmitChannelIngress`。

**方案**：文档 + 薄 facade RPC `SubmitIngress`：

| 字段               | gateway.loopback   | channel          |
| ------------------ | ------------------ | ---------------- |
| ingress_kind       | `gateway`          | `channel`        |
| adapter_id         | `gateway.loopback` | `feishu.default` |
| external_thread_id | 必填               | 必填             |
| external_user_id   | 可选               | 必填（binding）  |
| binding_policy     | 自动 bind session  | review/approve   |

内部仍调现有两条路径；**对外一个 mental model**。

---

## 4. 与三套系统的取舍表（避免过度设计）

| 借鉴项                    | 是否做               | 理由                                                         |
| ------------------------- | -------------------- | ------------------------------------------------------------ |
| Hermes 20+ 平台同进程     | ❌                    | 违背 service 边界；用 channeld 外围化                        |
| Hermes 50+ slash 命令     | ⚠️ 少量               | 仅 `/stop`→`InterruptSession`、binding 相关；不做全量 registry |
| PilotDeck `submitTurn` WS | ⚠️ 已有               | 用 gRPC `WatchSessionEvents`，不新造 WS Gateway              |
| PilotDeck projectKey      | ❌ v0.9 前            | Zen 已有 workspace_id；项目维度可后续加                      |
| OpenHuman Event Bus 全域  | ⚠️ 已有 runtime_event | 通道域继续用 diagnostic/outbox，不扩全局 bus                 |
| OpenHuman 并行 dispatch   | ❌                    | Zen task 模型下单 thread 单 task 更清晰；用 InterruptSession 处理抢话 |
| Zen outbox + binding      | ✅ 保持               | 核心差异化，继续 invest                                      |

---

## 5. 近期 6 周执行清单（可直接开 milestone）

### 第 1–2 周：A1 + A3

- [ ] Task 完成 hook → `queue_channel_assistant_response`  
- [ ] Service 内 `channel_delivery_ticker`（可配置 interval）  
- [ ] E2E smoke：mock Feishu HTTP → callback → ingress → task → delivery SENT  
- [ ] `build_external_thread_key()` domain 函数 + 全库替换  

### 第 3–4 周：A2 + B1 骨架

- [ ] 拆分 `workflow/{ingress,binding,delivery}.rs`  
- [ ] `zen-agent-channeld`：仅 Feishu webhook 转发 + gRPC SubmitChannelIngress  
- [ ] Operator doc：channeld 部署拓扑（service + channeld 两进程）  

### 第 5–6 周：C1 流式 egress（Feishu text only）

- [ ] `ChannelStreamDeliveryPort` + Feishu 实现  
- [ ] WatchSessionEvents 消费者（task 级）  
- [ ] 降级策略测试：edit 失败 → atomic send  
- [ ] `[Channel context]` prompt 块  

### 质量门禁（每个 PR）

```powershell
cargo test -p zen-agent-domain --test channel_domain_smoke -q
cargo test -p zen-agent-app --test channel_ingress_smoke -q
cargo test -p zen-agent-app --test channel_delivery_smoke -q
cargo test -p zen-agent-service --test grpc_smoke channel -q
cargo test -q -j 1
```

---

## 6. 推荐架构目标态

```mermaid
flowchart LR
    subgraph external [外围]
        IM[Feishu / Telegram / Email]
        CD[zen-agent-channeld]
    end

    subgraph service [zen-agent-service]
        IG[SubmitChannelIngress]
        BIND[Binding Store]
        TASK[Task Runtime]
        WATCH[WatchSessionEvents]
        OUT[Delivery Outbox]
        TICK[Delivery Ticker]
    end

    IM --> CD
    CD --> IG
    IG --> BIND
    BIND --> TASK
    TASK --> WATCH
    WATCH --> OUT
    OUT --> TICK
    TICK --> CD
    CD --> IM
```

这与 Zen 的 **Service 真相 + 薄 adapter + 可审计 outbox** 一致，同时补齐 Hermes/PilotDeck 的 **长驻连接** 与 **流式 IM UX**，而不退化成 Python/TS 单体网关。

---

## 7. 建议的下一步

若你准备落地，建议 **从 Phase A1（task 完成自动 queue + delivery ticker）** 开始——改动面最小、用户感知最强（飞书能自动收到回复）。  

你确认后，我可以在 `E:\taiyi-soft\zen-agent` 里按 A1 的 smoke 测试先行（TDD），再改 task completion hook 与 service ticker。