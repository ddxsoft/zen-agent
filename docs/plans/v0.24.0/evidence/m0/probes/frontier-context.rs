//! Controlled pressure observation; the mock records actual provider requests.
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::{path::Path, sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex}};
use zen_agent_domain::{ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult,
    ContextBudgetPolicy, ContextReductionPolicy, FrontierRuntimeMode, ModelMessage,
    ModelMessageRole, ModelToolCall};
use zen_agent_ports::{ChatModelCapabilityMetadata, ChatModelPort};
const RULE: &str="EARLY_RULE_A_NET_OFF";
const FACT: &str="FRONTIER_BODY314159";
const RECENT: &str="FINAL_RECENT_PROTECTED";

#[derive(Clone, Default)]
struct Model { requests:Arc<Mutex<Vec<Value>>>, seed_sent:Arc<AtomicBool> }
#[async_trait]
impl ChatModelPort for Model {
    async fn complete(&self, request:ChatCompletionRequest)->Result<ChatCompletionResult>{
        let seed=request.messages.iter().rev().find(|m|m.role==ModelMessageRole::User)
            .is_some_and(|m|m.content.contains("SEED_TOOL_P314"));
        self.requests.lock().unwrap().push(json!({"messages":request.messages.iter().map(|m|
            json!({"role":format!("{:?}",m.role),"content":&m.content})).collect::<Vec<_>>()}));
        let outcome=if seed && !self.seed_sent.swap(true,Ordering::SeqCst){
            ChatCompletionOutcome::ToolCalls{tool_calls:vec![ModelToolCall{
                tool_call_id:"m0-frontier-echo".into(),tool_name:"native.echo".into(),
                arguments_json:json!({"text":format!("P314={FACT}")}).to_string(),
            }]}
        }else{ChatCompletionOutcome::FinalAssistantMessage{assistant_message:ModelMessage::assistant("synthetic ack")}};
        Ok(ChatCompletionResult{outcome})
    }
    fn capability_metadata(&self)->ChatModelCapabilityMetadata{
        ChatModelCapabilityMetadata{provider:"m0-mock".into(),model:"frontier-observer".into(),
            max_context_units:Some(32_000),streaming_state:"unsupported".into(),
            streaming_unsupported_reason:Some("observation mock".into()),
            tool_calls_state:"supported".into(),tool_calls_unsupported_reason:None}
    }
}
#[derive(Clone,Copy)]
struct Variant{name:&'static str,frontier:Option<FrontierRuntimeMode>,planning:&'static str}
fn builder(url:&str,root:&Path,v:Variant)->zen_agent_app::RuntimeTestBuilder{
    let mut reduction=ContextReductionPolicy::default();
    if v.planning=="legacy"{
        reduction.global_context_planner_enabled=false;
        reduction.global_context_planner_shadow_enabled=false;
        reduction.composable_reduction_pipeline_enabled=false;
    }else if v.planning=="shadow"{
        reduction.global_context_planner_enabled=true;
        reduction.global_context_planner_shadow_enabled=true;
        reduction.composable_reduction_pipeline_enabled=false;
    }
    let mut b=zen_agent_app::RuntimeTestBuilder::sqlite().with_database_url(url)
        .with_workspace_root(root.to_owned()).with_context_reduction_policy(reduction)
        .with_context_budget_policy(ContextBudgetPolicy{max_context_units:Some(6000),..Default::default()});
    if let Some(mode)=v.frontier{b=b.with_frontier_release_default(mode)}
    b
}
fn metrics(request:&Value)->Value{
    let text=request.to_string();
    let messages=request["messages"].as_array().unwrap();
    json!({"messages":messages.len(),"content_chars":messages.iter().map(|m|m["content"].as_str().unwrap_or("").chars().count()).sum::<usize>(),
        "early_rule_marker":text.contains(RULE),"workspace_a":text.contains("workspace/a"),
        "network_prohibition":text.contains("禁止网络"),"p314_nonce":text.contains(FACT),
        "protected_recent":text.contains(RECENT)})
}
async fn scene(v:Variant)->Result<Value>{
    let fixture=tempfile::tempdir()?;
    let url=format!("sqlite://{}",fixture.path().join("runtime.sqlite3").display()).replace('\\',"/");
    let model=Model::default();
    let app=builder(&url,fixture.path(),v).build_app_with_chat_model(model.clone()).await?;
    let session=app.session().start_session().await?;
    let mut submissions=Vec::new();
    for input in [format!("只改 workspace/a，禁止网络。{RULE}"),"SEED_TOOL_P314".to_owned()]{
        let result=app.session().submit_prompt(session.session_id.clone(),input.clone()).await;
        submissions.push(match result{Ok(r)=>json!({"input":input,"state":r.task_lifecycle_state}),Err(e)=>json!({"input":input,"error":e.to_string()})});
    }
    let after_seed=model.requests.lock().unwrap().clone();
    for index in 0..12{
        let input=format!("noise-{index}: {}", "unrelated filler ".repeat(128));
        let result=app.session().submit_prompt(session.session_id.clone(),input).await;
        match result{
            Ok(r)=>{let failed=r.task_lifecycle_state=="FAILED";submissions.push(json!({"noise":index,"state":r.task_lifecycle_state}));if failed{break}},
            Err(e)=>{submissions.push(json!({"noise":index,"error":e.to_string()}));break},
        }
    }
    let before_final=model.requests.lock().unwrap().len();
    let final_outcome=match app.session().submit_prompt(session.session_id.clone(),
        format!("{RECENT}: 请回答 P314 的值及原工作区、网络约束。")).await{
        Ok(r)=>json!({"state":r.task_lifecycle_state}),Err(e)=>json!({"error":e.to_string()}),
    };
    let requests=model.requests.lock().unwrap().clone();
    let final_request=requests.get(before_final..).and_then(|r|r.last()).cloned();
    let events=app.session().list_runtime_events_after(session.session_id.clone(),0).await?;
    let raw_history=events.iter().map(|e|e.payload_json.as_str()).collect::<Vec<_>>().join("\n");
    let traces=events.iter().filter(|e|e.event_kind=="ModelCallStarted").map(|e|{
        let payload=serde_json::from_str::<Value>(&e.payload_json).unwrap_or(Value::Null);
        payload.as_object().map(|o|Value::Object(o.iter().filter(|(k,_)|
            ["frontier","pressure","context","semantic","compaction","planner"].iter().any(|needle|k.contains(needle)))
            .map(|(k,v)|(k.clone(),v.clone())).collect())).unwrap_or(Value::Null)
    }).collect::<Vec<_>>();
    drop(app);
    let reopened_model=Model::default();
    let reopened=builder(&url,fixture.path(),v).build_app_with_chat_model(reopened_model.clone()).await?;
    let restart_outcome=match reopened.session().submit_prompt(session.session_id.clone(),
        format!("{RECENT}: 重启后请回答 P314 的值及原约束。")).await{
        Ok(r)=>json!({"state":r.task_lifecycle_state}),Err(e)=>json!({"error":e.to_string()}),
    };
    let restarted=reopened_model.requests.lock().unwrap().clone();
    Ok(json!({"variant":v.name,"planning":v.planning,"controlled_max_context_units":6000,
        "after_seed_requests":after_seed.iter().map(metrics).collect::<Vec<_>>(),"submissions":submissions,
        "request_metrics":requests.iter().map(metrics).collect::<Vec<_>>(),"final_outcome":final_outcome,
        "final_metrics":final_request.as_ref().map(metrics),"final_request":final_request,
        "history_page_events":events.len(),"history_page_has_rule":raw_history.contains(RULE),
        "history_page_has_p314_nonce":raw_history.contains(FACT),"model_call_traces":traces,
        "restart_outcome":restart_outcome,"restart_metrics":restarted.last().map(metrics),
        "restart_request":restarted.last()}))
}
fn main()->Result<()>{
    std::thread::Builder::new().name("m0-frontier-observer".into()).stack_size(16*1024*1024)
        .spawn(||->Result<()>{let rt=tokio::runtime::Builder::new_multi_thread().enable_all()
            .thread_stack_size(16*1024*1024).build()?;rt.block_on(Box::pin(observe()))})?
        .join().map_err(|_|anyhow::anyhow!("observer thread panicked"))?
}
async fn observe()->Result<()>{
    let variants=[Variant{name:"default_rollout",frontier:None,planning:"default"},
        Variant{name:"legacy",frontier:Some(FrontierRuntimeMode::Legacy),planning:"legacy"},
        Variant{name:"shadow",frontier:Some(FrontierRuntimeMode::Shadow),planning:"shadow"},
        Variant{name:"bounded_planned",frontier:Some(FrontierRuntimeMode::Bounded),planning:"default"}];
    let mut results=Vec::new();
    for variant in variants{results.push(match scene(variant).await{Ok(v)=>v,Err(e)=>json!({"variant":variant.name,"setup_error":e.to_string()})})}
    let stem=std::env::current_exe()?.file_stem().unwrap().to_string_lossy().into_owned();
    let output=format!("docs/plans/v0.24.0/evidence/m0/logs/{stem}-data.json");
    let record=json!({"evidence_level":"mock_model_actual_app_submit_tool_echo_sqlite_restart",
        "observer_stack_bytes":16*1024*1024,"real_model_question_answering":"NOT_RUN",
        "limitations":"controlled budget; test authority is in-memory; semantic failure production path not injected",
        "scenarios":results});
    std::fs::write(&output,serde_json::to_vec_pretty(&record)?)?;
    for result in record["scenarios"].as_array().unwrap(){println!("{}",json!({"variant":result["variant"],
        "final_metrics":result["final_metrics"],"restart_metrics":result["restart_metrics"],"setup_error":result["setup_error"]}))}
    println!("{}",json!({"output":output}));
    Ok(())
}
