# ZenKB 知识接入

ZenKB 是独立服务。Zen 通过版本化 REST 使用指定实例和库，两个项目各自安装、启动并保留各自数据。普通 Zen 构建和测试不需要在线 KB；Zen 不管理 KB、Worker 或 Ollama 进程。

1. 在 KB 管理边界创建消费客户端，仅授予所需库的 search/read。保存 instance_id、collection ID 与消费密钥；不要使用管理员凭据。通过认证的 `/api/v1/capabilities` 复核契约 2.x/3.x 和 retrieval readiness。
2. 复制 `examples/knowledge/zenkb.toml` 到当前 profile 的 `knowledge/` 目录，填写 endpoint、expected_instance_id、allowed_addresses、collection_ids、backend_id 和 trust_policy_ref。环境中保存密钥，配置只写 credential_env 名与 credential_refs。不要在 URL 或命令行传密钥。
3. 重启 Zen service，显式登记该 profile 授权来源，再执行主动连接检查。

```powershell
zen config external-source-trust upsert --source-kind knowledge --source-id zenkb-local --transport http --credential-scope knowledge --permission read --allow-network-egress
zen knowledge list
zen knowledge inspect zenkb-local
zen knowledge check zenkb-local
```

source-id 必须与 profile backend_id 一致。workspace 只能收紧 profile 授权；它不能自行增加网络或凭据权限。HTTP 只允许显式批准的 loopback；远端使用 HTTPS、批准 IP 和系统证书验证。所有 DNS 解析地址须被批准；不跟随重定向、不使用环境代理。每次业务操作重新读取凭据并复核当前信任。

默认 required=false，源故障时降级；required=true 会阻断依赖该源的检索操作。prompt_retrieval 的 disabled/manual 不自动检索。HTTP 命中为 Unverified，经过原内容检查后才回注。自动检索整体 500ms（包含 HTTP 与 guard），top_k 8、token budget 1024、渲染 4096 字节。知识工具 query 4096 字节、top_k 20、fetch 32768 字节、最终 JSON 65536 字节；适配器与 KB 取较小上限。

停用 enabled=false 或移除配置并重启，会使旧会话句柄不可用，不删除 KB 资料、客户端或索引。KB 撤权/密钥轮换会影响旧句柄下次 fetch，不能使用 binding 缓存正文。更新本地环境凭据后再次连接检查。

同实例重接保留原 backend_id/expected_instance_id；原 scope 和私有 binding 尚存且未过期时重新鉴权。跨会话、15 分钟过期或重启丢失 binding 后重新搜索。保留旧版本和验签键时，更新/签名键轮换后的旧引用仍精确回读；删除/清理/摘要不匹配明确失败，不取 latest 替代。换另一 KB 实例必须创建新 backend_id、expected_instance_id 和信任登记，旧句柄不能迁移。

`zen knowledge check` 只验证连接与能力，不证明完整模型链。真实验收由 ZenKB 仓库 `ops/verify_m4.py --mode e2e` 显式启动隔离 API/Worker 并执行：

```powershell
cargo test --locked -p zen-agent-service --test zenkb_product -- --ignored --test-threads=1
```

该六项测试需要编排器提供仅本机的 M4_CONTROL_ENDPOINT 和临时 M4_CONTROL_TOKEN；缺环境明确失败，普通构建中的 ignored 不计为 passed。只替换生成模型，真实 service、session、adapter、KB、guard、回注仍执行。详见 KB 的 `docs/operations/zen-integration.md`。

当前 M4 是获准先行的工程实现。M3 质量仍为 NO_GO，正式 M4/v1.0 保持 HOLD_M3_QUALITY；不据此宣布 Zen v0.22.3 资格通过。

本轮工程验证记录见 `docs/zenkb-integration-verification.md`。最终功能复跑通过，但冷模型和热态 e2e-08 均出现过 500ms 超时；超时按原策略降级或阻断。热态功能通过不代表时延稳定性已合格。

## 本机契约 3 接入

Zen 支持契约 2.x 和 3.x。契约 3 的 `rrf` 命中没有重排分数；`model_rerank` 必须携带有限分数及模型身份，响应与命中身份须一致。排序方式与模型身份按实际值写入元数据。

本机启动入口是 `./scripts/start-local-zenkb.ps1`。它从 `.zen-agent/secrets/zenkb-local.dpapi` 解密消费密钥，仅向子服务环境注入 `ZENKB_LOCAL_KEY`，并设置 `ZENKB_SEARCH_BUDGET_MS=15000`。加密文件仅可由原 Windows 用户在本机解密；profile 和凭据均被 Git 忽略。脚本不会停止既有服务，重启前须确认并停止当前 Zen 服务进程。

启动后运行 `zen knowledge check zenkb-local` 和 `zen knowledge search "查询内容" --backend zenkb-local` 验证。来源默认自动检索、可选；仅授予搜索和读取权限。
