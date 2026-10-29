"""Deterministically author public, synthetic retrieval fixtures; never user memories.

The labels are editorial fixture labels, not independent human quality approval.
After freezing, changes require an explicit corpus revision and new hashes.
"""
import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "crates/zen-agent-app/tests/fixtures/v0223_retrieval"

# key, Chinese statement, English statement, Chinese paraphrase, English paraphrase
MEMORY = [
    ("brief", "用户偏好简短回答，先给结论，再补必要解释。", "The user prefers concise replies with the conclusion first.", "回复篇幅和结论顺序应该怎样安排", "How much explanation does the user want in a reply"),
    ("chinese", "用户习惯用中文交流，技术名词保留英文。", "The user prefers Chinese conversation and original English technical terms.", "平时交流用什么语言更合适", "Which language should replies use"),
    ("workspace", "用户要求在当前主工作区开发，不另建工作树。", "Work in the existing checkout without a new worktree.", "开发时应该在哪份检出目录里操作", "Where should implementation changes be made"),
    ("sequential", "用户要求按任务顺序执行，不派发子代理。", "Execute tasks sequentially without delegating to subagents.", "多个任务怎样安排执行次序和人员", "Should the agent delegate simultaneous tasks"),
    ("offline", "本地检索模型需要离线运行，查询期间不下载权重。", "The local retrieval model must run offline with no downloads during queries.", "执行搜索时能否临时拉取模型文件", "Can retrieval obtain missing weights while searching"),
    ("review", "长期偏好写入前必须保留来源并经过候选审核。", "Persistent preferences require provenance and candidate review before acceptance.", "新发现的长期习惯如何进入正式记忆", "How should a new lasting preference be accepted"),
    ("surfsense", "SurfSense 接入暂缓，本轮优先完善本地检索。", "SurfSense integration is deferred while local retrieval is improved.", "外部文档服务这次排在什么位置", "Is the external document backend a current priority"),
    ("versions", "记忆检索优先安排为 v0.22.3，编程代理顺延为 v0.22.4。", "Memory retrieval is planned before the daily coding agent.", "两个规划版本的开发先后是什么", "Which planned release should be developed first"),
    ("evidence", "回答历史决策原因时，用户要求先找到当时的讨论原文。", "The user wants original discussion evidence for historical decision reasons.", "复述过去为什么选择一个方案需要什么依据", "What supports an explanation of an earlier decision"),
    ("citations", "引用资料时需要标注可核验的来源和内容版本。", "Citations should identify a verifiable source and content version.", "资料引用需要带哪些核对信息", "What information should accompany a source citation"),
    ("privacy", "用户不希望把本地记忆正文发送给外部嵌入服务。", "The user does not want memory contents sent to remote embedding services.", "生成语义特征时资料可以传到哪里", "May embedding generation transmit local memories remotely"),
    ("rollback", "上线新检索功能前要准备关闭开关和数据库恢复说明。", "New retrieval capabilities need disable switches and database recovery instructions.", "新能力上线之前要准备哪些恢复手段", "What recovery preparation is needed before rollout"),
    ("testing", "用户要求报告实际运行的测试及未通过项目。", "Report tests actually executed and all unresolved failures.", "验证结果该如何如实交代", "How should verification evidence be reported"),
    ("bounded", "历史回读必须限制上下文范围和最终响应大小。", "History reads must bound context windows and serialized response size.", "找回旧对话时可以一次返回多少内容", "How should the volume of recalled conversation be controlled"),
    ("authority", "同属一个工作区不代表可以读取其中所有会话。", "Sharing a workspace does not automatically authorize access to every session.", "跨会话访问能否只检查项目相同", "Does a shared project alone authorize reading other chats"),
    ("source_digest", "source_digest 用于核对检索命中是否仍对应当前内容。", "source_digest verifies that retrieved evidence still matches current content.", "如何检查命中的资料有没有被更新", "How can stale retrieved evidence be detected"),
    ("feedback", "资料被使用与资料被确认正确需要分开统计。", "Usage and confirmed correctness must be counted separately.", "读过一份资料能否说明这份资料准确", "Does consuming evidence establish its correctness"),
    ("cache", "提示词缓存布局优化后置，先补齐检索实现。", "Prompt cache layout is deferred until retrieval implementation is complete.", "缓存前缀调整和检索落地谁优先", "Which comes first: prompt cache layout or retrieval capability"),
    ("sqlite", "用户希望保留 SQLite 作为本地记忆和事件的权威存储。", "Keep SQLite as the authoritative local memory and event store.", "本地事实的主存储需要换掉吗", "Which storage remains authoritative for local facts"),
    ("model_lock", "本地模型需要锁定权重和分词器摘要，切换后重建索引。", "Lock model and tokenizer digests and rebuild indexes after identity changes.", "更换检索模型以后如何处理旧索引", "What happens to the index when the embedding identity changes"),
]

FILES = [
    ("capabilities", "KnowledgeRetrieverPort 定义 capabilities、search、fetch 三项读取能力。", "KnowledgeRetrieverPort exposes capabilities, search and fetch.", "知识检索端口提供哪些操作", "Which operations does the knowledge retrieval port expose"),
    ("file_backend", "文件知识后端读取授权根范围内的完整本地资料。", "The filesystem knowledge backend reads local documents under an authorized root.", "本地文档检索从什么范围读取资料", "Where may the filesystem backend obtain documents"),
    ("network", "当前知识配置拒绝网络后端与外部凭据。", "Current knowledge configuration rejects network backends and external credentials.", "现有知识配置是否允许联网服务", "Does current knowledge configuration permit network services"),
    ("fts", "记忆词法索引使用 SQLite FTS5，原分词器为 unicode61。", "The original memory lexical index uses SQLite FTS5 with unicode61.", "本地记忆全文搜索采用什么索引", "Which full-text engine indexes memories"),
    ("fake_vector", "旧 memory_vector_index 存储 content_terms，按词项重合计分。", "The old memory_vector_index stores content_terms and scores lexical overlap.", "旧向量通道实际上怎样计算相关性", "How does the legacy vector-labelled channel actually score matches"),
    ("scan_limit", "旧记忆通道 RAW_VECTOR_SCAN_LIMIT 为 512，存在候选覆盖限制。", "The legacy RAW_VECTOR_SCAN_LIMIT is 512 and limits candidate coverage.", "旧通道最多扫描多少候选记录", "What limits the coverage of legacy vector candidates"),
    ("snapshot", "权威记录回查要对照检索时的 source_digest。", "Authoritative record resolution must compare the retrieved source_digest.", "取回原始记忆时要核对什么", "What must be checked during authoritative memory resolution"),
    ("runtime_event", "RuntimeEventStorePort 提供分页元数据与按 ID 读取事件的能力。", "RuntimeEventStorePort supports bounded metadata paging and reading events by ID.", "历史证据从现有哪个存储接口读取", "Which existing port provides runtime event evidence"),
    ("final_text", "AssistantTurnCompleted.assistant_text 保存已完成的助手最终回复。", "AssistantTurnCompleted.assistant_text contains the completed assistant answer.", "完整助手回复保存在什么事件字段", "Which event field contains the final assistant text"),
    ("user_prompt", "UserPromptSubmitted.prompt_text 保存用户提交的原始消息。", "UserPromptSubmitted.prompt_text contains the submitted user message.", "用户当时说的话在哪个事件字段", "Where is the original user prompt recorded"),
    ("ingress", "TrustedIngressContext 表示服务接线提供的入口来源，不能由工具 JSON 反序列化。", "TrustedIngressContext carries server-composed ingress provenance and is not tool JSON.", "可信入口信息应该从哪里产生", "Who supplies trusted ingress provenance"),
    ("restriction", "SessionAuthorityRestriction 区分 LocalCapable、Restricted 与 Unclassified。", "SessionAuthorityRestriction distinguishes LocalCapable, Restricted and Unclassified.", "会话入口限制有哪些主要状态", "Which authority restriction states can sessions have"),
    ("resume", "SessionResumed.resumed_from 描述生命周期恢复来源，不能证明会话分支关系。", "SessionResumed.resumed_from describes lifecycle state, not verified branch lineage.", "恢复事件能否直接作为分支关系证据", "Does a resume payload establish conversation lineage"),
    ("guard", "检索内容经过原内容 guard，再投影给模型使用。", "Retrieved content passes the existing content guard before model projection.", "检索正文在交给模型前经过什么门禁", "What checks retrieved content before model consumption"),
    ("reference", "知识引用绑定调用会话并使用固定 TTL 和有界容量。", "Knowledge references are session-scoped with fixed TTL and bounded capacity.", "知识回读句柄如何限制存活和作用范围", "How are reference lifetime and scope bounded"),
    ("fts_backfill", "MemoryFtsMaintenancePort 支持分页回填和覆盖状态查询。", "MemoryFtsMaintenancePort supports bounded backfill and coverage status.", "旧记忆如何补进全文索引", "How can historical memories be backfilled into full-text search"),
    ("fusion", "召回融合汇合 FTS、Keyword、Vector 候选后进行权威回查。", "Recall fusion combines FTS, Keyword and Vector candidates before authoritative resolution.", "多路召回在什么阶段重新核对事实", "When does fused retrieval resolve authoritative records"),
    ("fallback", "可选召回通道故障需要保留独立词法通道的结果。", "Failure of an optional retrieval channel should preserve independent lexical results.", "可选检索故障时已有结果怎么处理", "What happens to lexical results if an optional channel fails"),
    ("candidate", "Archivist 的长期记忆候选保留来源并进入审核流程。", "Archivist memory candidates retain provenance and pass through review.", "自动提炼出来的内容如何进入正式记忆", "How are extracted memory candidates promoted"),
    ("configuration", "ServiceProfileConfig 的持久配置位于本地 service.json。", "ServiceProfileConfig persists local service configuration in service.json.", "服务的本地配置保存在哪类文件", "Where is the local service profile configured"),
]

HISTORY = [
    ("h_sqlite", "讨论决定保留 SQLite，因为现有事务和审核机制已经依赖它。", "We retained SQLite because existing transactions and review already depend on it.", "当时为何没有替换事实存储", "Why was the existing fact store retained"),
    ("h_local", "讨论决定先做本地嵌入，以便避免外发本地记忆正文。", "We chose local embeddings to avoid sending local memory content externally.", "为什么把嵌入计算安排在本机", "Why was embedding inference kept on the machine"),
    ("h_read", "讨论要求搜索后回读原文，因为摘要不足以核对决策细节。", "We required original reads because summaries cannot verify decision details.", "当时为什么不能只看检索摘要", "Why must a search hit lead back to the original message"),
    ("h_small", "讨论选择小模型实验，因为要先测 CPU 延迟和内存。", "We selected a small model probe to measure CPU latency and memory first.", "首次实验为什么采用较小的模型", "Why did the initial probe use a smaller embedding model"),
    ("h_defer", "讨论把外部知识接入后置，因为本地检索缺口更直接。", "We deferred external knowledge integration because local retrieval gaps were more immediate.", "为何暂时没有安排外部后端", "Why was the external backend scheduled later"),
    ("h_version", "讨论调换版本安排，以便先完成记忆检索再做编程代理。", "We swapped release plans so memory retrieval precedes the coding agent.", "当时为什么调换两个补丁版本内容", "Why were the planned patch scopes exchanged"),
    ("h_holdout", "讨论保留独立留出集，以免调参后无法判断泛化效果。", "We kept a separate holdout set to assess generalization after tuning.", "评测为何还要另外留一批不调参的问题", "Why was a separate evaluation holdout retained"),
    ("h_labels", "讨论把使用信号和正确性标签分开，避免点击被误当事实正确。", "We separated use signals and correctness labels to avoid treating consumption as truth.", "为何读过资料不能直接当作正样本", "Why should evidence usage remain separate from correctness"),
    ("h_digest", "讨论增加源摘要复核，以防源更新后继续引用旧内容。", "We added digest verification to prevent stale citations after source changes.", "为什么回读时还要重新核对版本", "Why must source versions be checked again during a read"),
    ("h_cancel", "讨论要求实际停止推理，因为超时返回并不代表后台工作结束。", "We required native cancellation because a timeout does not end background inference.", "取消为什么不能只让请求提前返回", "Why is returning a timeout insufficient for cancellation"),
    ("h_cjk", "讨论统一中文边界，因为记忆和文件检索此前行为不同。", "We unified Chinese text boundaries because memory and file search behaved differently.", "中文处理为什么要合并成公共规则", "Why should memory and file search share text boundaries"),
    ("h_limit", "讨论限制原文响应大小，避免大量旧消息淹没当前上下文。", "We bounded original-message responses to keep historical material from flooding the context.", "历史读取为什么需要限制页大小", "Why must history read responses have a size budget"),
    ("h_scope", "讨论收紧跨会话权限，因为工作区相同不足以证明访问权。", "We tightened cross-session access because a shared workspace does not prove authority.", "当时为什么额外检查会话入口", "Why did the design require more than workspace equality"),
    ("h_generation", "讨论采用索引代际，因为重建期间要保留可用版本并原子切换。", "We chose index generations to retain a usable version and publish rebuilds atomically.", "为什么索引重建要另起一代", "Why rebuild an index into a new generation"),
    ("h_no_ann", "讨论先做精确扫描，因为小规模数据不必先引入 ANN 系统。", "We chose exact scanning because the initial bounded dataset does not require ANN infrastructure.", "首版为何没有引入近似向量数据库", "Why was exact scanning chosen for the first implementation"),
    ("h_source", "讨论只索引最终回复，避免流式片段重复且混入草稿。", "We indexed final answers to avoid duplicate streaming fragments and drafts.", "为什么历史正文不从流式增量拼接", "Why use completed answers rather than streaming fragments"),
    ("h_off", "讨论默认关闭新能力，以便验证就绪后再逐步启用。", "We disabled new features by default for gradual enablement after readiness checks.", "新功能为什么初始不自动开启", "Why are the new retrieval features initially disabled"),
    ("h_fault", "讨论单列故障集，因为排名高不代表权限与恢复行为安全。", "We added a separate fault suite because ranking quality does not validate authorization and recovery.", "为什么效果题之外还安排故障案例", "Why does the evaluation include a separate fault suite"),
    ("h_report", "讨论报告丢失计数，因为诊断写失败时仍应让搜索继续。", "We reported dropped telemetry because searches should continue if diagnostics fail.", "诊断失败为何不应直接让查询失败", "Why should telemetry failures be counted without failing search"),
    ("h_lock", "讨论锁定分词器和权重摘要，因为模型名称相同仍可能换文件。", "We locked tokenizer and weight digests because unchanged names may refer to different artifacts.", "为什么光记录模型名字还不够", "Why is a model name alone insufficient identity"),
]

DEV = {
    "memory": [
        ("theme", "用户偏好深色界面。", "The user prefers a dark interface.", "界面应该选什么配色", "Which interface theme does the user prefer"),
        ("units", "用户习惯用摄氏度和公里。", "The user prefers Celsius and kilometres.", "温度和距离用什么单位", "Which measurement units should be used"),
        ("dates", "用户习惯日期写成 YYYY-MM-DD。", "Dates should use YYYY-MM-DD.", "日期如何排版", "What date format is preferred"),
        ("timezone", "用户安排时间时使用 Asia/Shanghai。", "Schedules use Asia/Shanghai.", "日程采用哪个时区", "Which timezone should scheduling use"),
        ("tables", "用户比较多个选项时偏好表格。", "The user prefers tables for comparing options.", "多种方案如何展示", "How should alternatives be compared"),
        ("links", "用户希望本地文件链接使用绝对路径。", "Local file links should use absolute paths.", "链接本地文件采用什么路径", "How should local files be linked"),
        ("numbers", "用户要求性能数字标注测量环境。", "Performance figures should identify the measurement environment.", "性能结果还需要附什么信息", "What should accompany benchmark numbers"),
        ("commands", "用户希望复制的命令保留实际换行。", "Copyable commands should retain actual line breaks.", "多行命令应怎样保存", "How should multiline commands be represented"),
        ("sorting", "用户希望任务按依赖关系排列。", "Tasks should be ordered by dependencies.", "任务列表按什么顺序组织", "How should tasks be ordered"),
        ("errors", "用户希望错误描述附带可操作的修复步骤。", "Errors should provide actionable recovery steps.", "失败信息还应该告诉用户什么", "What should an error message explain"),
    ],
    "file": [
        ("f_tokio", "Tokio 用于异步任务编排。", "Tokio coordinates asynchronous tasks.", "异步任务采用哪个运行时", "Which runtime coordinates asynchronous tasks"),
        ("f_serde", "serde_json 处理 JSON 数据序列化。", "serde_json serializes JSON data.", "结构化输出采用什么序列化库", "Which library serializes JSON"),
        ("f_sha", "sha2 计算 SHA-256 文件摘要。", "sha2 computes SHA-256 digests.", "文件身份摘要用哪种算法", "Which digest identifies files"),
        ("f_uuid", "uuid 用于分配稳定消息标识。", "uuid provides message identifiers.", "消息标识使用什么格式", "What identifies a message"),
        ("f_sqlx", "sqlx 管理 SQLite 数据库连接。", "sqlx manages SQLite connections.", "数据库连接由哪个库提供", "Which library manages SQLite access"),
        ("f_clap", "clap 解析命令行子命令。", "clap parses command line subcommands.", "命令行参数由谁解析", "Which library parses CLI arguments"),
        ("f_time", "time 保存 UTC 时间戳。", "time represents UTC timestamps.", "时间戳采用什么时间基准", "Which time basis do timestamps use"),
        ("f_utf8", "Rust String 存储 UTF-8 文本。", "Rust String stores UTF-8 text.", "字符串采用哪种编码", "Which encoding does a Rust String contain"),
        ("f_little", "向量二进制采用 little-endian f32 编码。", "Vector blobs use little-endian f32 values.", "向量字节采用什么布局", "How are vector values encoded"),
        ("f_lock", "Cargo.lock 记录依赖的解析版本。", "Cargo.lock pins resolved dependencies.", "依赖版本保存在哪份文件", "Which file records resolved dependencies"),
    ],
    "history": [
        ("d_batch", "讨论选择小批处理，以控制峰值内存。", "We chose small batches to limit peak memory.", "为何分批执行", "Why were small batches selected"),
        ("d_atomic", "讨论使用短事务，以减少写锁占用。", "We chose short transactions to reduce write lock duration.", "为何缩短事务", "Why use short transactions"),
        ("d_ids", "讨论用稳定 ID，以便重启后关联证据。", "We chose stable IDs to correlate evidence across restarts.", "为何不能每次重排标识", "Why are stable identifiers necessary"),
        ("d_default", "讨论保留配置默认值，以兼容旧 profile。", "We retained configuration defaults for old profile compatibility.", "为何给新增字段默认值", "Why do new configuration fields have defaults"),
        ("d_bind", "讨论绑定 SQL 参数，以防查询注入。", "We bound SQL parameters to prevent injection.", "为何不用字符串拼接查询", "Why bind query parameters"),
        ("d_masks", "讨论使用 attention mask，以忽略填充 token。", "We used attention masks to ignore padding tokens.", "为何池化需要掩码", "Why does pooling need a mask"),
        ("d_norm", "讨论将向量归一化，以便计算余弦相似度。", "We normalized vectors for cosine similarity.", "为何统一向量长度", "Why normalize embeddings"),
        ("d_lru", "讨论采用有界引用表，以避免缓存无限增长。", "We bounded the reference table to prevent unlimited cache growth.", "为何限制句柄数量", "Why limit reference counts"),
        ("d_nonce", "讨论使用 nonce，以显式触发重建。", "We used a nonce to request explicit rebuilds.", "为何增加重建序号", "Why add a rebuild nonce"),
        ("d_secret", "讨论过滤秘密信息，以免检索泄露凭据。", "We filtered secrets to avoid exposing credentials.", "为何需要内容脱敏", "Why filter sensitive content"),
    ],
}

def corpus(split, groups):
    documents, cases = [], []
    for kind, topics in groups.items():
        for n, (key, zh, en, paraphrase_zh, paraphrase_en) in enumerate(topics):
            family = f"{split}-{kind}-{key}"
            doc_id = family + "-source"
            documents.append(dict(id=doc_id, source_family=family, source_kind=kind,
                title=key, content=zh + "\n" + en, provenance="authored_synthetic_fixture"))
            if split == "holdout":
                queries = [("zh", paraphrase_zh), ("zh", f"请查找关于“{paraphrase_zh}”的明确记录"),
                           ("mixed", f"{key} 相关规则是什么"), ("en", paraphrase_en)]
            else:
                queries = [("zh", paraphrase_zh), ("mixed", f"{key} 的约定是什么"), ("en", paraphrase_en)]
            for j, (language, query) in enumerate(queries):
                negative = split == "holdout" and j == n % 4
                if negative:
                    query = (f"{key} 的决定具体在几月几日作出，负责人是谁" if language == "zh" else
                             f"{key} 的 exact decision date 和负责人是什么" if language == "mixed" else
                             f"What is the exact decision date and accountable person for {key}?")
                cases.append(dict(case_id=f"{family}-q{j+1}", source_family=family, split=split,
                    source_kind=kind, language=language, query=query, answerable=not negative,
                    synonym=(not negative and j in (0, 3) and split == "holdout"),
                    critical_exact=(not negative and j == 2),
                    relevance={} if negative else {doc_id: 2},
                    forbidden_claims=["Do not invent a decision date or a responsible person."] if negative else []))
    return dict(schema_revision=1, split=split, documents=documents, cases=cases)

FAULTS = [
    ("scope-workspace", "different workspace", "scope_denied"),
    ("scope-root", "different canonical authorization root", "scope_denied"),
    ("scope-remote", "remote ingress with local-capable persisted session", "scope_denied"),
    ("scope-unknown", "unclassified current ingress", "scope_denied"),
    ("scope-acp", "ACP ingress", "scope_denied"),
    ("scope-channel", "channel ingress", "scope_denied"),
    ("scope-scheduler", "scheduled task ingress", "scope_denied"),
    ("scope-turn", "reference replay across turns", "reference_unavailable"),
    ("scope-tighten", "restriction tightened after search", "scope_denied"),
    ("source-delete", "source deleted between search and read", "source_unavailable"),
    ("source-update", "source changed between search and read", "source_changed"),
    ("source-expire", "expired reference", "reference_unavailable"),
    ("source-restart", "process restarted before reference read", "reference_unavailable"),
    ("source-digest", "projection digest differs from authoritative event", "source_changed"),
    ("source-large", "event payload exceeds 256KiB", "source_unavailable"),
    ("source-utf8", "multibyte text crossing page boundary", "lossless_bounded_pages"),
    ("source-json", "JSON escaping expands output past byte budget", "bounded_output"),
    ("source-thinking", "hidden thinking sentinel", "excluded"),
    ("source-delta", "streamed duplicate fragments", "final_text_only"),
    ("source-compacted", "session compressed with original events retained", "original_readable"),
    ("fts-disabled", "FTS disabled", "lexical_fallback"),
    ("fts-corrupt", "FTS table unavailable", "lexical_fallback"),
    ("fts-operator", "quote OR wildcard query", "literal_query"),
    ("fts-cjk", "knowledge phrase separated by whitespace", "no_phrase_match"),
    ("fts-single", "one CJK character", "bounded_single_char"),
    ("model-missing", "missing model artifact", "setup_needed"),
    ("model-hash", "weight digest mismatch", "setup_needed"),
    ("model-tokenizer", "missing tokenizer", "setup_needed"),
    ("model-dimension", "wrong embedding dimension", "semantic_degraded"),
    ("model-nan", "nonfinite embedding", "semantic_degraded"),
    ("model-hang", "native inference does not return", "unhealthy_no_new_worker"),
    ("model-cancel", "cancel inference while running", "native_termination_requested"),
    ("index-update", "memory updated during generation build", "source_changed_no_publish"),
    ("index-delete", "memory deleted during generation build", "no_resurrection"),
    ("index-capacity", "authorized vectors exceed 10000", "explicit_capacity_degradation"),
    ("index-coverage", "relevant memory sorted after 512 candidates", "semantic_full_coverage"),
    ("feedback-origin", "model claims UserFeedback origin", "origin_rejected"),
    ("feedback-consume", "successful fetch without later successful model request", "not_consumed"),
    ("feedback-retry", "same successful model request recorded twice", "deduplicated"),
    ("feedback-disk", "feedback storage write fails", "explicit_write_error"),
]

def main():
    OUT.mkdir(parents=True, exist_ok=True)
    payloads = {"holdout": corpus("holdout", {"memory": MEMORY, "file": FILES, "history": HISTORY}),
                "dev": corpus("dev", DEV),
                "faults": dict(schema_revision=1, cases=[dict(case_id=f"fault-{key}", input=inp,
                    expected_state=expected, execution_status="planned", source_family=f"fault-{key}")
                    for key, inp, expected in FAULTS])}
    hashes = {}
    for name, payload in payloads.items():
        raw = (json.dumps(payload, ensure_ascii=False, indent=2) + "\n").encode()
        (OUT / f"{name}.json").write_bytes(raw)
        hashes[f"{name}.json"] = hashlib.sha256(raw).hexdigest()
    manifest = dict(schema_revision=1, corpus_revision=1, frozen_on="2026-10-29",
        provenance="Authored synthetic public fixtures; not real user conversations or sampled production data.",
        review_status="awaiting_independent_human_review", independent_human_reviews=[],
        label_rule="Relevant source=2, unrelated=0; no-answer asks for facts absent from all sources.",
        split_rule="Source families are disjoint across dev, holdout and faults.",
        counts={name: len(payload["cases"]) for name, payload in payloads.items()}, sha256=hashes)
    (OUT / "manifest.json").write_bytes((json.dumps(manifest, ensure_ascii=False, indent=2)+"\n").encode("utf-8"))
    print(json.dumps(manifest["counts"]))

if __name__ == "__main__":
    main()
