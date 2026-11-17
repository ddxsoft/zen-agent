//! M0 observation only: capture the real memory tool continuation with a mock model.
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::{atomic::{AtomicUsize, Ordering}, Arc, Mutex};
use zen_agent_domain::{ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult,
    ModelMessage, ModelToolCall};
use zen_agent_ports::{ChatModelCapabilityMetadata, ChatModelPort};

const BODY: &str = "P314 authorized archive fact: entitlement=ALLOWED314159BODY";
const NONCE: &str = "ALLOWED314159BODY";

#[derive(Clone, Default)]
struct CaptureModel {
    calls: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<Value>>>,
}
#[async_trait]
impl ChatModelPort for CaptureModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        self.requests.lock().unwrap().push(json!({"messages":request.messages.iter().map(|m|
            json!({"role":format!("{:?}",m.role),"content":&m.content})).collect::<Vec<_>>()}));
        let outcome = if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            ChatCompletionOutcome::ToolCalls { tool_calls: vec![ModelToolCall {
                tool_call_id:"m0-memory-observation".into(),
                tool_name:"memory.recall_on_demand".into(),
                arguments_json:json!({"query_text":"P314","scopes":["USER","WORKSPACE"],
                    "limit":5,"char_budget":4096}).to_string(),
            }] }
        } else {
            ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message:ModelMessage::assistant("synthetic observer finished"),
            }
        };
        Ok(ChatCompletionResult {outcome})
    }
    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata { provider:"m0-mock".into(),model:"memory-observer".into(),
            max_context_units:Some(32_000),streaming_state:"unsupported".into(),
            streaming_unsupported_reason:Some("observation mock".into()),
            tool_calls_state:"supported".into(),tool_calls_unsupported_reason:None }
    }
}

fn main() -> Result<()> {
    std::thread::Builder::new().name("m0-memory-observer".into()).stack_size(16*1024*1024)
        .spawn(|| -> Result<()> {
            let runtime=tokio::runtime::Builder::new_multi_thread().enable_all()
                .thread_stack_size(16*1024*1024).build()?;
            runtime.block_on(Box::pin(observe()))
        })?.join().map_err(|_|anyhow::anyhow!("observer thread panicked"))?
}
async fn observe() -> Result<()> {
    let fixture=tempfile::tempdir()?;
    let model=CaptureModel::default();
    let app=zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(fixture.path().to_owned())
        .build_app_with_chat_model(model.clone()).await?;
    let saved=app.memory().remember_user_memory("P314 evidence".into(),BODY.into()).await?;
    let session=app.session().start_session().await?;
    // The trigger shares no terms with the memory; inspect the captured first call too.
    let reply=app.session().submit_prompt(session.session_id.clone(),"zxqvbn".into()).await?;
    let approval=if let Some(id)=reply.approval_request_id.clone() {
        match app.task().respond_approval(id,"approve".into(),"M0 synthetic read observation".into()).await {
            Ok(result)=>json!({"state":result.task_lifecycle_state}),
            Err(error)=>json!({"error":error.to_string()}),
        }
    } else {Value::Null};
    let events=app.session().list_runtime_events_after(session.session_id.clone(),0).await?
        .into_iter().map(|e|json!({"kind":e.event_kind,"payload":serde_json::from_str::<Value>(&e.payload_json).unwrap_or(Value::Null)})).collect::<Vec<_>>();
    let requests=model.requests.lock().unwrap().clone();
    let first_has_body=requests.first().is_some_and(|r|r.to_string().contains(NONCE));
    let tool_messages=requests.iter().flat_map(|r|r["messages"].as_array().unwrap()).filter(|m|
        m["role"].as_str()==Some("Tool")).cloned().collect::<Vec<_>>();
    let model_tool_has_body=tool_messages.iter().any(|m|m["content"].as_str().unwrap_or("").contains(NONCE));
    let stored_id=serde_json::to_value(&saved.memory_id)?;
    let tool_payloads=tool_messages.iter().map(|m|serde_json::from_str::<Value>(
        m["content"].as_str().unwrap_or("")).unwrap_or(Value::Null)).collect::<Vec<_>>();
    let matching_citations=tool_payloads.iter().filter_map(|p|p["citations"].as_array())
        .flatten().filter(|c|c["memory_id"]==stored_id).count();
    let no_session=app.memory().recall_memory_on_demand_for_test(zen_agent_app::MemoryOnDemandRecallInput {
        workspace_id:session.workspace_id.clone(),session_id:None,query_text:"P314".into(),
        scopes:vec!["USER".into(),"WORKSPACE".into()],limit:5,min_score:None,char_budget:4096,
    }).await?;
    let exe=std::env::current_exe()?;
    let stem=exe.file_stem().unwrap().to_string_lossy();
    let output=format!("docs/plans/v0.24.0/evidence/m0/logs/{stem}-data.json");
    let record=json!({"evidence_level":"mock_model_actual_app_submit_and_tool_dispatch_local_sqlite",
        "observer_stack_bytes":16*1024*1024,"tokio_worker_stack_bytes":16*1024*1024,
        "input_memory":BODY,"stored_memory_id":stored_id,"session_id":session.session_id,
        "task_state_before_approval":reply.task_lifecycle_state,"approval_outcome":approval,"events":events,
        "model_calls":model.calls.load(Ordering::SeqCst),
        "initial_model_request_contains_body":first_has_body,"tool_messages":tool_messages,
        "model_tool_result_contains_body":model_tool_has_body,"matching_tool_citations":matching_citations,
        "tool_payloads":tool_payloads,"requests":requests,
        "no_session_test_helper_projection":no_session,
        "limitations":"test authority is in-memory; no Team identity or real-model answer validation"});
    std::fs::write(&output,serde_json::to_vec_pretty(&record)?)?;
    println!("{}",json!({"output":output,"model_calls":model.calls.load(Ordering::SeqCst),
        "initial_body_present":first_has_body,"tool_body_present":model_tool_has_body,
        "matching_tool_citations":matching_citations,
        "tool_message_count":record["tool_messages"].as_array().unwrap().len(),
        "no_session_state":record["no_session_test_helper_projection"]["state"],
        "no_session_citations":record["no_session_test_helper_projection"]["citations"].as_array().map(Vec::len)}));
    Ok(())
}
