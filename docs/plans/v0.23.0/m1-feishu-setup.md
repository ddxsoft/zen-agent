# M1 飞书机器人最小接入

本说明对应 T2.1/T2.2/T3.1/T3.2。已登记且启用的成员通过可信机器人事件进入自己的 Workspace/Session，无需先做 OAuth。服务登录与 CLI/TUI/ACP 共用认证已实现，T4 资源授权和 T5 启动开放门已完成离线验证；真实部署按 [开放 runbook](m1-open-gate-runbook.md) 检查数据根。当前用于测试/维护环境，service/channeld 均绑定 loopback；只按需代理 Webhook 和下述登录入口。

## 一份 profile

沿用 `zen-agent-service init-profile --root-dir E:/zen-demo` 生成的 `E:/zen-demo/.zen-agent`，只维护其中的 service.json。下面是最小示例；stub 用于离线接入验证，实际模型沿用现有 chat_model 配置。

```json
{
  "bind_address": "127.0.0.1:50051",
  "chat_model": { "provider": "stub" },
  "auth": {
    "mode": "team_enforced",
    "listen_address": "127.0.0.1:8089",
    "channel_bridge_secret_ref": "env:ZEN_CHANNEL_BRIDGE_SECRET"
  },
  "feishu": {
    "app_id": "cli_your_app",
    "tenant_key": "your_tenant_key",
    "app_secret_ref": "env:FEISHU_APP_SECRET",
    "verification_token_ref": "env:FEISHU_VERIFICATION_TOKEN",
    "callback_public_url": "https://agent.example.com/webhook/feishu"
  }
}
```

`webhook_listen_addr` 默认 127.0.0.1:8088，路径从 callback_public_url 派生，adapter 固定 feishu.default。app_id、tenant_key 是完整精确值，展示 summary 不参与身份或 API 调用。配置只在启动时投影到运行时；旧配置修改/配对接口不能覆盖团队 profile 或授予团队成员资格。

在启动 service 的环境中设置飞书 App Secret、Verification Token，以及独立的桥凭据。桥凭据至少 32 个可见 ASCII 字节，使用随机值；service/channeld 两个进程读取同一凭据引用。channeld 只需 ZEN_CHANNEL_BRIDGE_SECRET，不读取飞书 App Secret 或 Verification Token。service 启动时会检查所需环境引用，错误不回显 secret。

启用飞书 Encrypt Key 时，在 feishu 中增加 `"encrypt_key_ref": "env:FEISHU_ENCRYPT_KEY"`，service 环境设置该变量；事件按原始 body 验签、解密和去重。回调使用服务端时钟，精确应用/租户或五分钟时间窗不匹配时拒绝。

login 块可省略，机器人仍工作。启用浏览器设备登录时，增加 `"login": { "redirect_uri": "https://agent.example.com/auth/feishu/callback" }`，并在飞书应用后台登记完全相同的回调地址。授权页使用 accounts.feishu.cn，服务端只调用固定 v3 token 和 user_info 接口；App Secret 和飞书 access token 不进入客户端。

新增 profile 会明确写入 `auth.mode=local_dev_single_user`，限 loopback 且不能配置团队飞书；现有 profile 缺 auth 时需要显式补齐。团队飞书使用上述 `team_enforced`。本地模式会将旧无主 Session 归属到禁用的本地哨兵身份及默认 Workspace，并记录行数，重复启动不重复归属；这类开发库不能直接作为团队库打开。

## 离线登记成员

由宿主维护者直接执行，不开放匿名管理 API。先创建用户，再用返回的 UUID 登记完整范围的 open_id：

```text
zen-agent-service team-admin --database-url sqlite://E:/zen-demo/.zen-agent/state.sqlite3 create-user --display-name Alice
zen-agent-service team-admin --database-url sqlite://E:/zen-demo/.zen-agent/state.sqlite3 link-feishu-identity --user-id <UUID> --app-id cli_your_app --tenant-key your_tenant_key --open-id ou_alice
```

同用户重复登记幂等；已有身份不能改绑到另一用户。不按姓名/邮箱推断身份，不从回调自动创建用户。对第二位成员分别创建/登记；不要通过旧 approve-binding 或 pairing 完成团队注册。停用使用既有 `team-admin ... disable-user --user-id <UUID>`。

## 飞书应用与公网路由

在企业自建应用启用机器人，订阅 `im.message.receive_v1`，按需要申请接收单聊、群聊 @机器人，以及以机器人身份发送消息的权限，并发布到相应成员可见范围。群聊 @机器人足以验证接入，不要求读取群内所有消息。配置请求地址为 callback_public_url；Verification Token、可选 Encrypt Key 与 profile 的环境引用一致。

使用平台事件中可信的 sender open_id 登记用户。群内 A/B 的会话路由分别包含 UserId；回复仍发送到原始 chat_id，内部路由键不会用作飞书接收地址。同群会话上下文隔离不改变群消息本身的可见范围。

公网 HTTPS 代理只开放：

| 路径 | 内部目标 | 当前状态 |
| :--- | :--- | :--- |
| POST /webhook/feishu | http://127.0.0.1:8088/webhook/feishu | channeld → 带独立凭据的 service 桥 → 飞书验签/成员映射 |
| GET /auth/device、POST /auth/device | http://127.0.0.1:8089 的同路径 | 启用 login 时提供确认页与 CSRF/Cookie 校验 |
| POST /auth/device/start、POST /auth/device/poll | http://127.0.0.1:8089 的同路径 | 启用 login 时提供设备协议；五分钟期限、五秒轮询 |
| GET /auth/feishu/callback | http://127.0.0.1:8089/auth/feishu/callback | 启用 login 时提供一次性 state 回调 |
| GET /api/v1/me、POST /auth/token/revoke | http://127.0.0.1:8089 的同路径 | 仅接受已登记、启用成员的 Zen Bearer token |
| gRPC、管理/资源/下载路由 | 不向公网开放 | 团队认证、资源授权与迁移尚未完成 |

登录代理必须保留公网 Host/Origin 和 Cookie；安全 Cookie 要求浏览器使用 HTTPS。不要改写 Host 为 loopback，也不要在代理日志记录查询串中的 code/state、请求体、Authorization 或 Cookie。gRPC 仅通过受保护传输接入，开放范围由已收口 RPC 白名单和逐请求授权共同限制。

代理需保留原始请求 body 及 X-Lark-Request-Timestamp、X-Lark-Request-Nonce、X-Lark-Signature；不得把普通用户 bearer 当作桥凭据。文件链接只能使用后续受授权的下载入口，不提供本地路径直链。

协议与权限依据：[飞书接收事件与安全校验](https://open.feishu.cn/document/server-docs/event-subscription-guide/event-subscription-configure-/encrypt-key-encryption-configuration-case)、[消息概述](https://open.feishu.cn/document/uAjLw4CM/ukTMukTMukTM/reference/im-v1)、[消息 FAQ](https://open.feishu.cn/document/uAjLw4CM/ukTMukTMukTM/reference/im-v1/guide/faq)。

## 启动

```text
zen-agent-service serve --profile-dir E:/zen-demo/.zen-agent
zen-agent-channeld serve --profile-dir E:/zen-demo/.zen-agent
```

可先用 `zen-agent-channeld check-config --profile-dir ...` 查看非敏感网络投影。旧 `serve --config channeld.toml` 仍可读取，与 --profile-dir 互斥；如需转发到受保护的 service，应在 TOML 的 service 中设置相同 channel_bridge_secret_ref，并在 service profile 中配置 auth。无需第二份 app_id/tenant_key 或用户白名单。

离线已覆盖两名成员同群隔离、同人首次并发/重复回调、未知/停用及错误范围拒绝、旧 Active 绑定不能放行和跨 owner 路由拒绝。尚未执行真实飞书配置验证，最终真机闭环随 M1 阶段验收完成。


## 设备登录协议（T3.1）

T3.2 的共用客户端使用同一套 gRPC 协议；HTTP 协议保留如下：

1. POST /auth/device/start，JSON 包含 device_kind（cli/tui/acp）与 label；返回 device_secret、user_code、verification_uri、expires_in=300、interval=5。设备凭据不能当作用户 token。
2. 用户在自己的浏览器打开 verification_uri，输入设备显示的 user_code，提交后跳转飞书。页面 Cookie 采用 Secure/HttpOnly/SameSite=Lax，POST 需要同源 Origin 和 CSRF；浏览器不提交目标 UserId 或 return_url。
3. 设备每五秒 POST /auth/device/poll（JSON device_secret）。authorization_pending 表示等待，slow_down 表示过早；complete 一次性返回 token、user_id 与 expires_in。Zen token 默认三十天，服务端只保存 SHA-256；任何一步失败或请求到期都重新开始登录。
4. GET /api/v1/me 和 POST /auth/token/revoke 使用 Authorization: Bearer <Zen token>，不支持 query token。撤销、到期、停用成员立即影响后续认证。

同一协议在 TeamAuthControl 的 StartDeviceLogin/PollDeviceLogin/WhoAmI/RevokeCurrentToken 提供给共用客户端。更改应用、租户、secret 或回调配置必须重启服务：所有尚未兑换的登录请求失效，需要重新发起；已经签发的 Zen token 不因配置重启而自动撤销。

团队模式在启动前只读复核归属；不完整时拒绝启动并报告问题行，不补默认 owner。成功启动后 health/ready 的 data_ready=true 仅表示本次启动检查通过；登录可用不等于真实部署已验收。检查命令和停止条件见 [开放 runbook](m1-open-gate-runbook.md)。旧 mobile OIDC 不能进入团队模式。

协议依据：[飞书新版用户令牌](https://open.larkoffice.com/document/authentication-management/access-token/get-user-access-token?lang=zh-CN)、[飞书授权码](https://open.feishu.cn/document/common-capabilities/sso/api/obtain-oauth-code)、[火山引擎官方 v3 授权码示例](https://docs.volcengine.com/docs/vector-database-vikingdb/upload-feishu-document-1?lang=zh)。

## CLI/TUI/ACP 一次登录（T3.2）

实际可执行文件名为 `zen`：

```powershell
zen --endpoint https://zen.example.com auth login --label "work laptop"
zen --endpoint https://zen.example.com auth status
zen --endpoint https://zen.example.com auth logout
```

登录显示确认 URL 和用户码，在浏览器完成确认后自动保存 Zen token；最长等待五分钟，Ctrl-C 取消。未配置 login 时会提示管理员启用飞书登录配置并重启。URL/用户码之外不输出设备密钥或 token，命令不接受 token 参数。

凭据复用系统 keyring，以规范化后的服务 scheme/host/port 隔离。CLI、TUI、ACP 在同一操作系统用户和同一服务地址下共享，无需分别登录；地址改变需重新登录。普通 RPC 与流式请求都在发起时读取当前凭据，旧连接也不会继续复用已清除的 token。跨机器使用 HTTPS 和系统信任的服务证书；仅 loopback 允许 HTTP。系统安全存储不可用时明确报错，不回退明文文件。

三端共用 endpoint 解析顺序：显式 --endpoint → ZEN_AGENT_ENDPOINT → --profile-dir/client.json → 默认 http://127.0.0.1:50051。ACP 支持 --profile-dir，认证错误通过协议错误返回；它不会向 stdout 输出登录提示文本或启动另一套浏览器登录。

logout 先清除本地凭据，再在十秒内尝试服务端撤销。若服务端不可达，结果会说明本地已清除、撤销未确认，原 token 可能仍有效至到期；需要联系管理员处理。认证失败后按同一地址运行 auth login，再手动重试或重连 TUI。退出影响后续请求；不会主动中断已经建立的流。

T3.2 的集中本地 fixture 证明客户端认证行为；真实飞书授权、系统 keyring 与 HTTPS 部署联调仍留待最终验收。团队业务入口受 T5 启动检查与当前资源授权约束。


T4.1 已收口部分资源入口：Session/Task 与保留产物按当前用户授权；Admin 无权读取他人私有内容，Provider 模型切换及通道启停要求当前 Admin。T4.2 已完成 Memory/History 的 owner 查询/引用边界和 Knowledge 的目标项目授权合同；T4.3 已完成执行、审批与后台续跑的身份贯通和旧无身份活动授权失效，T5 已接入只读启动检查，并为 SubmitPrompt/RespondApproval 接入可信 actor 和父资源授权后受控放行。其余未收口 RPC 保持拒绝；真实生产开放需另记录实际数据根的检查和部署证据。

团队模式关闭旧 mobile OIDC 与 HTTP 挂载。若保留已配置的 mobile_http 段，仅使用 access_database_path 指向的既有数据库读取历史资源；旧 identity/member/bindings 文件和旧监听端口不启用。使用 Zen token 访问统一团队 HTTP 服务的 `/api/v1/team/artifacts/:id`、`/api/v1/team/outputs/:id`、`/api/v1/team/document_exports/:id` 及其 `/pdf`、`/pages/:page` 下载路径。无可信 UserId 归属的记录保持不可访问；不从旧 hash 自动认领。
