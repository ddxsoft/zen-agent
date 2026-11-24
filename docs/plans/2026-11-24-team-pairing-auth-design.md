# Team 模式无飞书登录设计：管理员一次性设备配对码

**日期**：2026-11-24
**目标版本**：`v0.25.0`（Cargo 工作区版本：`0.25.0-alpha.1`）
**基线**：`c9c6ce3c`
**目标场景**：10–20 人小团队在纯内网 Linux 单机节点部署 `zen-agent-service`，通过统一的 Team HTTP 服务支持 Team Web、CLI 及未来小团队手机 App，彻底解除对飞书的强制依赖。

---

## 一、背景与决策范围

当前 `TeamEnforced` 模式虽已具备 `team_api_tokens`（30 天有效、`zen_<64 hex>`、支持禁用用户联动撤权）与抽象的 `TeamIdentityService`，但存在三处耦合：
1. 设备登录流程仅对接飞书 OAuth，无飞书配置时成员无法完成登录；
2. 合法访问 `origin` 从 `feishu.login.redirect_uri` 推导，未配飞书时退回硬编码 `"https://localhost"`，导致经内网 HTTPS 反代访问被 `Host`/`Origin` 校验拒绝；
3. Team Web 将 Token 仅存页面 JS 内存，刷新即登出，无法支撑一次性配对码的日常体验。

**已确认的产品与架构边界**：
- **仅实现管理员一次性设备配对码（无密码）**：零密码运维成本，覆盖 `web`、`mobile`、`cli`、`tui`、`acp` 全客户端。
- **飞书解除强制依赖、保留为可选**：无 `[feishu]` 配置即可启动 `TeamEnforced` 并正常完成配对码登录；现有飞书 OAuth 与 `channeld` 代码及测试保留不动。
- **宿主机 CLI + 管理员 HTTP/Web 双入口签码**：首任管理员由宿主机 `team-admin` 冷启动，日常管理员可在 Team Web 直接发码。
- **Web 端改用 `HttpOnly` 会话 Cookie**：刷新/重开标签页不掉线、防 XSS 窃取、登出与禁用立即失效；手机 App 与 CLI 继续使用 Bearer Token。

---

## 二、配置去飞书依赖与数据模型

### 1. `AuthProfileConfig` 增加 `public_origin`
- 在 `crates/zen-agent-core/src/local_profile.rs` 的 `AuthProfileConfig` 中增加 `pub public_origin: Option<String>`。
- 校验规则：仅允许标准 `origin`（无路径、无 query、无 fragment、无 userinfo），协议限定 `https://`（或开发态 `http://127.0.0.1` / `http://localhost`）。
- `TeamIngress::authentication_only` 推导 `origin` 的优先级：
  1. `auth.public_origin`；
  2. 兼容回退 `feishu.login.redirect_uri` 的 origin；
  3. `"https://localhost"`。
- 若同时配置了 `auth.public_origin` 与 `feishu.login.redirect_uri`，两者 origin 必须一致，否则启动 fail-closed。
- 未配置 `[feishu]` 时，飞书登录路由（`/auth/device/*`、`/auth/feishu/callback`）因 `provider = None` 返回 `503 login_not_configured`，配对码登录路由正常工作。

### 2. 新增 `team_pairing_codes` 表与禁用联动触发器
在 `crates/zen-agent-adapters/src/sqlite/team_schema.rs` 中幂等安装：

```sql
CREATE TABLE IF NOT EXISTS team_pairing_codes (
    pairing_id TEXT PRIMARY KEY,
    code_hash TEXT NOT NULL UNIQUE,
    user_id TEXT NOT NULL REFERENCES team_users(user_id),
    issued_by TEXT, -- NULL 表示宿主机 team-admin 签发；否则为管理员 user_id
    allowed_device_kind TEXT, -- NULL 表示不限；或限定 web/mobile/cli/tui/acp
    label TEXT NOT NULL DEFAULT '',
    expires_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    redeemed_at INTEGER,
    revoked_at INTEGER
);
CREATE INDEX IF NOT EXISTS team_pairing_codes_by_user
    ON team_pairing_codes(user_id, created_at DESC);
```

- **禁用联动**：由于既有数据库不会重建已存在的 `IF NOT EXISTS` 触发器，新增独立触发器 `team_revoke_disabled_user_pairings`：

```sql
CREATE TRIGGER IF NOT EXISTS team_revoke_disabled_user_pairings
AFTER UPDATE OF enabled ON team_users WHEN NEW.enabled=0
BEGIN
    UPDATE team_pairing_codes SET revoked_at=unixepoch()
        WHERE user_id=NEW.user_id AND redeemed_at IS NULL AND revoked_at IS NULL;
END;
```

- 启动迁移同时补执行一条针对已禁用用户的清理 `UPDATE`，确保已有库升级后不存在遗留有效配对码。
- `device_kind` 统一允许 `"web" | "mobile" | "cli" | "tui" | "acp"`，兑换后签发记录复用现有 `team_api_tokens`。

---

## 三、配对码签发与 1 步原子兑换流程

### 1. 配对码规格
- 格式：`zen_pair_<32 位小写十六进制>`（128 bit CSPRNG 随机熵）；数据库仅存 SHA-256 哈希，原文仅在签发时返回一次，后续不可再查询。
- 有效期：默认 **600 秒（10 分钟）**，允许范围 `60..=3600` 秒。
- 配额与前置校验：单用户同时最多保留 **5 个**未过期、未消费、未撤销的配对码；禁止为已禁用用户或 `UserId::local_single_user()` 签发。

### 2. 两条签发与管理入口
- **宿主机 CLI**（`bins/zen-agent-service/src/team_admin.rs`）：
  - `zen-agent-service team-admin issue-pairing-code --user-id <UUID> [--device-kind <KIND>] [--label <TEXT>] [--ttl-secs 600]`
  - `zen-agent-service team-admin revoke-pairing-code --pairing-id <UUID>`
- **管理员 HTTP API**（`bins/zen-agent-service/src/team_management.rs`，强制 `OrgRole::Admin` 鉴权并写审计）：
  - `POST /api/v1/team/users/:user_id/pairing-codes`：签发一次性配对码，返回 `pairing_id`、`pairing_code`、`expires_at`、`allowed_device_kind` 及标准扫码负载（含 `origin` + `pairing_code`，供未来手机 App 扫码一键完成地址与配对码填入）。
  - `GET /api/v1/team/users/:user_id/pairing-codes`：返回该成员配对码状态列表（仅元数据，不含原文）。
  - `DELETE /api/v1/team/pairing-codes/:pairing_id`：撤销尚未消费的配对码。

### 3. 1 步原子兑换接口：`POST /auth/pairing/redeem`
- 加入 `http_authorize` 公开白名单（仍受 `Host`/`Origin`/无 query/8 KiB 请求体限制校验）。
- 请求体：`{ "pairing_code": "zen_pair_...", "device_kind": "web|mobile|cli|tui|acp", "label": "设备备注" }`。
- 单个 SQLite `BEGIN IMMEDIATE` 事务内原子完成：
  1. 校验配对码格式、`device_kind` 与 `label`（长度 ≤ 128、无控制字符）；
  2. 执行条件更新：
     ```sql
     UPDATE team_pairing_codes
        SET redeemed_at = ?1
      WHERE code_hash = ?2
        AND redeemed_at IS NULL
        AND revoked_at IS NULL
        AND expires_at > ?1
        AND (allowed_device_kind IS NULL OR allowed_device_kind = ?3)
        AND EXISTS(SELECT 1 FROM team_users WHERE user_id = team_pairing_codes.user_id AND enabled = 1)
     RETURNING pairing_id, user_id, label
     ```
  3. 未命中统一返回 `400 invalid_pairing_code`（不暴露具体原因，防止探测）；
  4. 命中则同事务向 `team_api_tokens` 写入新签发的 30 天 `zen_<64 hex>` 令牌（`label` 优先取兑换入参，空则回退签发默认标签）。
- 响应按 `device_kind` 分流：
  - `web`：下发 `Set-Cookie`（见第四节），JSON 返回 `{ "user_id", "expires_in", "auth_mode": "cookie" }`，**不返回明文 Token**；
  - `mobile` / `cli` / `tui` / `acp`：JSON 返回 `{ "token": "zen_...", "user_id", "expires_in", "auth_mode": "bearer" }`，不下发 Cookie。

---

## 四、Web `HttpOnly` 会话 Cookie 鉴权、CSRF 防护与前端改造

### 1. 会话 Cookie 与双模鉴权
- Cookie 格式：`zen_team_session=<zen_token>; Path=/; HttpOnly; SameSite=Strict; Max-Age=2592000`；当 `ingress.origin` 以 `https://` 开头时附加 `Secure`。
- `http_authorize` 优先读取 `Authorization: Bearer`；无 Bearer 头时从 `Cookie` 头提取 `zen_team_session`（同一请求出现多个同名 Cookie 时拒绝 `401 invalid_token`，防 Cookie 走私）。
- Bearer 与 Cookie 解析出的 Token 均走同一条 `auth.authenticate(token, ExecutionOrigin::RemoteHttp)` 链路，注入 `TeamTokenHash` 与 `ActorContext`。
- `POST /auth/token/revoke` 同时支持 Bearer 与 Cookie 凭证，撤销数据库令牌并下发 `Max-Age=0` 的 `Set-Cookie` 清空浏览器 Cookie。

### 2. Cookie 写请求的纵深 CSRF 防护
当请求通过 Cookie 鉴权且方法非 `GET`/`HEAD` 时，强制同时满足：
1. Cookie 自身 `SameSite=Strict`；
2. 必须携带 `Origin` 请求头且精确等于 `ingress.origin`；
3. 必须携带 `X-Zen-Requested-With: web` 自定义头。

`POST /auth/pairing/redeem` 当 `device_kind == "web"` 时同样校验 `Origin == ingress.origin` 与 `X-Zen-Requested-With: web`，防止 Login CSRF。

### 3. Team Web 前端改造（`bins/zen-agent-service/assets/team/`）
- 启动时先调用 `GET /api/v1/me`（`credentials: 'same-origin'`）：200 直接进入工作台，401 展示登录面板。
- 移除 JS 内存 `token` 变量；所有 `fetch` 改为 `credentials: 'same-origin'`，非 GET 请求统一携带 `X-Zen-Requested-With: web`。
- 登录面板默认提供“输入一次性配对码 + 设备备注”表单，原有飞书设备登录作为可选次级入口保留。
- 管理员“成员管理”视图为启用成员提供“生成配对码”与“查看/撤销配对码”操作，弹窗一次性展示配对码、有效期与复制按钮。

---

## 五、模块落位、安全审计与验收标准

### 1. 模块落位
- `zen-agent-core`：`AuthProfileConfig::public_origin` 及校验。
- `zen-agent-ports`：直接扩展现有 `TeamLoginStorePort`（新增 `insert_pairing_code`、`list_pairing_codes`、`revoke_pairing_code`、`redeem_pairing_code`）。
- `zen-agent-adapters`：`team_schema.rs` 建表与触发器、`team_login_store.rs` SQLite 原子实现。
- `zen-agent-app`：`TeamAuthService` 配对码业务逻辑及 `device_kind` 扩展。
- `bins/zen-agent-service`：`team_admin.rs`、`team_management.rs`、`team_auth.rs`、`assets/team/*`、`team_deployment.rs` 与 `packaging/team/README.md`。

### 2. 安全与审计约束
- 配对码与设备 Token 原文绝不写入错误消息、日志、URL query 或审计表。
- 审计记录覆盖 `pairing_issued`、`pairing_revoked`、`pairing_redeemed`（仅记 `pairing_id`、`target_user_id`、`issued_by`、`device_kind`）。
- 非 `OrgRole::Admin` 访问发码/列码/撤码接口一律 `403 team.admin.required`。

### 3. 验收测试矩阵（全行为测试）
1. **无飞书启动**：无 `[feishu]` 配置 + 配置 `auth.public_origin`，`TeamEnforced` 正常启动；飞书端点返回 `503 login_not_configured`，配对端点正常。
2. **原子兑换与生命周期**：首次兑换成功、并发双兑换仅 1 次成功、过期/已撤销/设备类型不符/已禁用用户均返回 `400 invalid_pairing_code`；单用户有效码超 5 个拒绝；禁用用户触发器撤销未用配对码且重新启用后不可复活。
3. **Web Cookie 与 CSRF**：`web` 兑换返回 `HttpOnly; SameSite=Strict`（HTTPS 下含 `Secure`）且响应体不含明文 Token；凭 Cookie 访问读写 API 正常；缺 `Origin` 或 `X-Zen-Requested-With: web` 的 Cookie 写请求与 `web` 兑换请求均返回 `403`；重复同名 Cookie 返回 `401`；`POST /auth/token/revoke` 撤销令牌并清空 Cookie。
4. **手机/CLI 与飞书兼容**：`mobile`/`cli` 兑换返回 Bearer Token 且不下发 Cookie，后续 Bearer 调用正常；既有飞书 OAuth 测试全部通过。
