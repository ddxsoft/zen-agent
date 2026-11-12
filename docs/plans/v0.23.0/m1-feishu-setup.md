# M1 飞书机器人最小接入

本说明对应 T2.1/T2.2。已登记且启用的成员通过可信机器人事件进入自己的 Workspace/Session，无需先做 OAuth。T3 登录、T4 资源授权和 T5 迁移/受控开放仍待实现；当前用于测试/维护环境，service/channeld 均绑定 loopback，公网代理只转发 Webhook。

## 一份 profile

沿用 `zen-agent-service init-profile --root-dir E:/zen-demo` 生成的 `E:/zen-demo/.zen-agent`，只维护其中的 service.json。下面是最小示例；stub 用于离线接入验证，实际模型沿用现有 chat_model 配置。

```json
{
  "bind_address": "127.0.0.1:50051",
  "chat_model": { "provider": "stub" },
  "auth": {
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

login 块可省略，机器人仍工作。若为后续 T3 预留登录配置，可增加 `"login": { "redirect_uri": "https://agent.example.com/auth/feishu/callback" }`；当前不因此开放登录 API。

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
| /auth/feishu/callback | 后续 T3 的登录入口 | 预留；当前不转发，省略 login 时也不需要 |
| gRPC、管理/资源/下载路由 | 不向公网开放 | 团队认证、资源授权与迁移尚未完成 |

代理需保留原始请求 body 及 X-Lark-Request-Timestamp、X-Lark-Request-Nonce、X-Lark-Signature；不得把普通用户 bearer 当作桥凭据。文件链接只能使用后续受授权的下载入口，不提供本地路径直链。

协议与权限依据：[飞书接收事件与安全校验](https://open.feishu.cn/document/server-docs/event-subscription-guide/event-subscription-configure-/encrypt-key-encryption-configuration-case)、[消息概述](https://open.feishu.cn/document/uAjLw4CM/ukTMukTMukTM/reference/im-v1)、[消息 FAQ](https://open.feishu.cn/document/uAjLw4CM/ukTMukTMukTM/reference/im-v1/guide/faq)。

## 启动

```text
zen-agent-service serve --profile-dir E:/zen-demo/.zen-agent
zen-agent-channeld serve --profile-dir E:/zen-demo/.zen-agent
```

可先用 `zen-agent-channeld check-config --profile-dir ...` 查看非敏感网络投影。旧 `serve --config channeld.toml` 仍可读取，与 --profile-dir 互斥；如需转发到受保护的 service，应在 TOML 的 service 中设置相同 channel_bridge_secret_ref，并在 service profile 中配置 auth。无需第二份 app_id/tenant_key 或用户白名单。

离线已覆盖两名成员同群隔离、同人首次并发/重复回调、未知/停用及错误范围拒绝、旧 Active 绑定不能放行和跨 owner 路由拒绝。尚未执行真实飞书配置验证，最终真机闭环随 M1 阶段验收完成。
