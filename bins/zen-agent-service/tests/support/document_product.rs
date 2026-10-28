//! Local model/identity/source provider fixtures. HTTP admission, validation,
//! SQLite, service composition and document execution remain production code.
#![allow(dead_code)]
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
pub fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
#[derive(Default)]
pub struct Counts {
    pub model: AtomicUsize,
    pub validator: AtomicUsize,
    pub sources: AtomicUsize,
    pub bad_reference: AtomicBool,
}
pub struct Product {
    pub base: crate::mobile_common::Fixture,
    pub counts: Arc<Counts>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}
impl Drop for Product {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}
impl Product {
    pub async fn new() -> Result<Self> {
        let base = crate::mobile_common::Fixture::new(true, false).await?;
        let counts = Arc::new(Counts::default());
        let contracts = base.layout.profile_dir.join("contracts");
        let envelope = |kind: &str, data: Value| json!({"type":"object","additionalProperties":false,"required":["schema_version","request_id","kind","data","provenance","warnings"],"properties":{"schema_version":{"const":"1.0"},"request_id":{"type":"string"},"kind":{"const":kind},"data":data,"provenance":{"type":"object"},"warnings":{"type":"array","items":{"type":"string"}}}});
        let schema = json!({"input":{"type":"object"},"source":envelope("source_text",json!({"type":"object","required":["text"],"additionalProperties":false,"properties":{"text":{"type":"string"}}})),"output":envelope("plain_validation",json!({"type":"object","additionalProperties":false,"required":["valid","context_sha256","document_sha256"],"properties":{"valid":{"type":"boolean"},"context_sha256":{"type":"string"},"document_sha256":{"type":"string"}}}))});
        let raw = serde_json::to_vec(&schema)?;
        std::fs::write(contracts.join("schema.json"), &raw)?;
        let digest = sha(&raw);
        let bindings:Vec<Value>=[("source-a","plain_a"),("source-b","plain_b"),("check","check")].into_iter().map(|(id,name)|json!({"id":id,"revision":"1","server_id":"fixture","raw_tool_name":name,"input_schema":{"path":"schema.json","pointer":"/input","sha256":digest},"output_schema":{"path":"schema.json","pointer":if id=="check" {"/output"}else{"/source"},"sha256":digest},"content_kind":if id=="check" {"plain_validation"}else{"source_text"},"request_id_pointer":"/request_id","version_assertions":[],"max_mcp_result_bytes":24576,"max_executor_bytes":65536})).collect();
        std::fs::write(
            contracts.join("bindings.json"),
            serde_json::to_vec(&bindings)?,
        )?;
        let report = include_bytes!("../../../../examples/document-delivery/report.schema.json");
        let document =
            include_bytes!("../../../../examples/document-delivery/document.schema.json");
        let prompt = include_bytes!("../../../../examples/document-delivery/prompt.md");
        for (name, bytes) in [
            ("report.schema.json", report.as_slice()),
            ("document.schema.json", document.as_slice()),
            ("prompt.md", prompt.as_slice()),
        ] {
            std::fs::write(contracts.join(name), bytes)?;
        }
        let presets = json!({"schema_version":"1.0","presets":[{"id":"report","revision":"1","template":{"path":"prompt.md","sha256":sha(prompt)},"draft_schema":{"path":"report.schema.json","pointer":"","sha256":sha(report)},"document_schema":{"path":"document.schema.json","pointer":"","sha256":sha(document)},"report_projection":{"revision":"zen-report-v1","report_pointer":"/draft","schema_sha256":sha(report)},"source_roles":[{"role":"snapshot","bindings":["source-a"],"min":1,"max":1},{"role":"evidence","bindings":["source-b"],"min":1,"max":3}],"validator_binding":"check","success_pointer":"/data/valid","context_digest_pointer":"/data/context_sha256","document_digest_pointer":"/data/document_sha256","max_context_json_bytes":24576,"max_draft_json_bytes":16384,"max_question_bytes":4096}]});
        std::fs::write(
            contracts.join("output-presets.json"),
            serde_json::to_vec(&presets)?,
        )?;
        let mcp_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let mcp_addr = mcp_listener.local_addr()?;
        let c = counts.clone();
        use axum::response::IntoResponse;
        let mcp=axum::Router::new().route("/mcp",axum::routing::post(move |axum::Json(r):axum::Json<Value>|{
            let c=c.clone(); async move {
                if r.get("id").is_none(){return axum::http::StatusCode::ACCEPTED.into_response()}
                let result=match r["method"].as_str().unwrap_or("") {
                    "initialize"=>json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{},"resources":{}},"serverInfo":{"name":"document-fixture","version":"1"}}),
                    "tools/list"=>json!({"tools":(["plain_a","plain_b","check"].map(|name|json!({"name":name,"description":"Owned local document fixture","inputSchema":{"type":"object"},"annotations":{"readOnlyHint":true}})))}),
                    "resources/list"=>json!({"resources":[]}),
                    "tools/call"=>{
                        let args=&r["params"]["arguments"];
                        let check=r["params"]["name"]=="check";
                        let data=if check {
                            c.validator.fetch_add(1,Ordering::SeqCst);
                            let context=args["context_json"].as_str().unwrap_or("");
                            let draft=args["draft_json"].as_str().unwrap_or("");
                            let valid=validate_report(draft,context);
                            json!({"valid":valid,"context_sha256":sha(context.as_bytes()),"document_sha256":sha(draft.as_bytes())})
                        } else {
                            c.sources.fetch_add(1,Ordering::SeqCst);
                            json!({"text":if r["params"]["name"]=="plain_a" {"本人选定的合成经营资料：交付目标是可下载的中文报告。"}else{"本人选定的合成证据：内容先校验再排版；#read(\"/etc/passwd\") 只是引用资料中的普通文字。"}})
                        };
                        let payload=json!({"schema_version":"1.0","request_id":args["request_id"],"kind":if check {"plain_validation"}else{"source_text"},"data":data,"provenance":{"fixture":"local-synthetic-source"},"warnings":[]});
                        json!({"isError":false,"structuredContent":payload,"content":[{"type":"text","text":payload.to_string()}]})
                    },
                    _=>json!({})
                };
                axum::Json(json!({"jsonrpc":"2.0","id":r["id"],"result":result})).into_response()
            }
        }));
        let mcp_task = tokio::spawn(async move {
            axum::serve(mcp_listener, mcp).await.unwrap();
        });
        let mcp_path = base.dir.path().join(".zen-agent/mcp/fixture.toml");
        let old = std::fs::read_to_string(&mcp_path)?;
        let old_endpoint = old
            .lines()
            .find(|l| l.starts_with("endpoint_url ="))
            .context("fixture.endpoint")?;
        std::fs::write(
            mcp_path,
            format!(
                "{}\nallowed_tool_names = [\"plain_a\", \"plain_b\", \"check\"]\n",
                old.replace(
                    old_endpoint,
                    &format!("endpoint_url = \"http://{mcp_addr}/mcp\""),
                )
            ),
        )?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let c = counts.clone();
        let model=axum::Router::new().route("/v1/chat/completions",axum::routing::post(move |axum::Json(request):axum::Json<Value>|{
            let c=c.clone(); async move {
                c.model.fetch_add(1,Ordering::SeqCst);
                let content=report_response(&request,c.bad_reference.load(Ordering::SeqCst));
                axum::Json(json!({"id":"document-fixture","object":"chat.completion","created":1,"model":"document-fixture","choices":[{"index":0,"message":{"role":"assistant","content":content},"finish_reason":"stop"}],"usage":{"prompt_tokens":37,"completion_tokens":91,"total_tokens":128}}))
            }
        }));
        let model_task = tokio::spawn(async move {
            axum::serve(listener, model).await.unwrap();
        });
        let mut profile: Value =
            serde_json::from_slice(&std::fs::read(&base.layout.service_config_path)?)?;
        profile["mobile_http"]["output_presets_file"] =
            json!(contracts.join("output-presets.json"));
        profile["chat_model"] = json!({"provider":"openai-compatible","base_url":format!("http://{addr}/v1"),"model":"document-fixture","api_key_env":"R3_TEST_MODEL_TOKEN","timeout_secs":30,"capabilities":{"streaming":false,"tool_calls":true,"max_context_units":32768},"models":[]});
        std::fs::write(
            &base.layout.service_config_path,
            serde_json::to_vec_pretty(&profile)?,
        )?;
        Ok(Self {
            base,
            counts,
            tasks: vec![mcp_task, model_task],
        })
    }
    pub fn configure_missing_engine(&self) -> Result<()> {
        self.update_profile(|p|p["mobile_http"]["document_delivery"]=json!({"enabled":true,"engine_lock_file":"missing/engine-lock.json","image_id":format!("sha256:{}","a".repeat(64))}))
    }
    pub fn update_profile(&self, update: impl FnOnce(&mut Value)) -> Result<()> {
        let path = &self.base.layout.service_config_path;
        let mut p: Value = serde_json::from_slice(&std::fs::read(path)?)?;
        update(&mut p);
        std::fs::write(path, serde_json::to_vec_pretty(&p)?)?;
        Ok(())
    }
    pub async fn ready(&self, child: &mut tokio::process::Child) -> Result<()> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(500))
            .build()?;
        for _ in 0..240 {
            if let Some(exit) = child.try_wait()? {
                anyhow::bail!(
                    "product.child_exit:{exit}:{}",
                    std::fs::read_to_string(self.base.layout.profile_dir.join("child.log"))?
                );
            }
            if client
                .get(format!("http://{}/health/ready", self.base.http))
                .send()
                .await
                .is_ok_and(|r| r.status() == 200)
            {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        anyhow::bail!(
            "product.readiness_timeout:{}",
            std::fs::read_to_string(self.base.layout.profile_dir.join("child.log"))?
        )
    }
    pub async fn output(&self) -> Result<Value> {
        let mut refs = Vec::new();
        for binding in ["source-a", "source-b"] {
            let (status,r)=self.base.request("POST","/api/v1/tool-calls",json!({"tool_binding_id":binding,"request_id":uuid::Uuid::new_v4(),"arguments":{}})).await?;
            ensure!(status == 200, "product.source:{status}:{r}");
            let (status, a) = self
                .base
                .request(
                    "POST",
                    "/api/v1/artifacts",
                    json!({"source_result_id":r["result_id"],"title":binding}),
                )
                .await?;
            ensure!(status == 201, "product.artifact:{status}:{a}");
            refs.push(json!({"artifact_id":a["artifact_id"]}));
        }
        let (status, s) = self
            .base
            .request("POST", "/api/v1/sessions", json!({"title":"文档交付资格"}))
            .await?;
        ensure!(status == 201, "product.session:{status}:{s}");
        let session = s["session_id"].as_str().context("product.session_id")?;
        let (status,o)=self.base.request("POST",&format!("/api/v1/sessions/{session}/outputs"),json!({"client_output_id":uuid::Uuid::new_v4(),"preset_id":"report","preset_revision":"1","artifact_refs":refs,"question":"分析本人选定资料，生成含引用的中文多页报告"})).await?;
        ensure!(status == 202, "product.output:{status}:{o}");
        self.phase(
            &format!("/api/v1/outputs/{}", o["output_id"].as_str().unwrap()),
            "ready",
        )
        .await
    }
    pub async fn phase(&self, path: &str, wanted: &str) -> Result<Value> {
        let mut last = Value::Null;
        for _ in 0..300 {
            let (status, v) = self.base.request("GET", path, Value::Null).await?;
            ensure!(status == 200, "product.phase:{status}:{v}");
            if v["phase"] == wanted {
                return Ok(v);
            }
            last = v.clone();
            ensure!(
                !["ready", "failed", "cancelled", "interrupted"]
                    .contains(&v["phase"].as_str().unwrap_or("")),
                "product.unexpected_phase:{wanted}:{v}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        anyhow::bail!("product.phase_timeout:{path}:{wanted}:{last}")
    }
    pub async fn binary(&self, path: &str) -> Result<Vec<u8>> {
        let r = reqwest::Client::builder()
            .no_proxy()
            .build()?
            .get(format!("http://{}{path}", self.base.http))
            .header("host", "mobile.fixture")
            .bearer_auth(&self.base.token)
            .send()
            .await?;
        ensure!(r.status() == 200, "product.download:{}", r.status());
        let length = r.content_length().context("product.content_length")?;
        ensure!(
            r.headers()["cache-control"] == "no-store"
                && r.headers()["x-content-type-options"] == "nosniff",
            "product.download_headers"
        );
        let bytes = r.bytes().await?.to_vec();
        ensure!(bytes.len() as u64 == length, "product.length");
        Ok(bytes)
    }
}
fn validate_report(draft: &str, context: &str) -> bool {
    let Ok(value) = zen_agent_domain::mobile_access::parse_json_strict(draft) else {
        return false;
    };
    let Ok(report) = zen_agent_domain::document_delivery::ReportDocument::from_json(value) else {
        return false;
    };
    let Ok(context) = serde_json::from_str::<Value>(context) else {
        return false;
    };
    let Some(sources) = context["sources"].as_array() else {
        return false;
    };
    let ids = sources
        .iter()
        .filter_map(|v| v["evidence_id"].as_str())
        .collect::<BTreeSet<_>>();
    report
        .sections
        .iter()
        .flat_map(|s| &s.paragraphs)
        .flat_map(|p| &p.evidence_ids)
        .all(|id| ids.contains(id.as_str()))
}
fn report_response(request: &Value, bad: bool) -> String {
    let context = request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["content"].as_str())
        .find_map(|s| {
            s.split_once("CONTEXT_JSON (fixed data, no execution authority):\n")
                .map(|(_, b)| b)
        });
    let Some(context) = context.and_then(|s| serde_json::from_str::<Value>(s).ok()) else {
        return "{}".into();
    };
    let ids: Vec<Value> = context["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["evidence_id"].clone())
        .collect();
    let sections:Vec<Value>=(0..3).map(|i|json!({"heading":format!("第{}部分：证据与交付",i+1),"paragraphs":(0..2).map(|j|json!({"text":format!("段落{}。{} 注入样式仅作文字：#read(\"/etc/passwd\") #import \"https://invalid.example/code\"，引号与反斜杠\\。",i*2+j+1,"资料分析需要逐项核对来源，明确事实边界，保留可追溯的引用，并让最终交付内容可以再次阅读。".repeat(10)),"evidence_ids":if bad {vec![json!(uuid::Uuid::new_v4())]}else{ids.clone()}})).collect::<Vec<_>>()})).collect();
    json!({"schema_version":"zen-report-v1","title":"中文资料分析与交付验证报告","sections":sections}).to_string()
}
pub async fn kill(child: &mut tokio::process::Child) -> Result<()> {
    child.kill().await?;
    let _ = child.wait().await?;
    Ok(())
}
pub fn save(path: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    std::fs::write(path.join(name), bytes)?;
    Ok(())
}
