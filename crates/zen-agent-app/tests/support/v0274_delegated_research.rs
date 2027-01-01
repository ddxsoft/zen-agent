use anyhow::{Context, Result};
use serde_json::{json, Value};
use sqlx::{Connection, SqliteConnection};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::{SqliteRuntimeStateStore, TavilyWebRetrieval, ValidatedWebConfig};
use zen_agent_app::{
    RuntimeBuilder, RuntimeWebRetrievalDeps, SubmitPromptInput, TrustedIngressContext,
};
use zen_agent_core::SubagentProfileConfig;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, DelegatedTaskPlanDecision,
    DelegatedTaskPlanId, EffectiveToolNamePolicy, FrontierRuntimeMode, ModelMessage,
    ModelMessageRole, ModelToolCall, SubagentState, ToolNameProjectionSnapshot,
};
use zen_agent_ports::{
    ChatCompletionWithUsage, ChatModelPort, ChildLease, ClaimChild, ClaimResearchResume,
    DelegationParent, ModelAttemptContext, ResearchResultEvidenceRequest, ResearchRunStorePort,
    ReviewDelegatedPlan, SubagentRunStorePort,
};

#[path = "v0221_runtime.rs"]
mod fixture;

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(super) enum Scenario {
    Verified,
    InvalidReport,
    ForbiddenTools,
    OverBudget,
    BlockedHook,
    CredentialRotation,
    OutsideDomain,
    Expired,
    ParentCitesChild,
    ParentMetadataOnly,
    ParentDefersMerge,
    ParentResumes,
    ResumeRepairRejected,
    ResumeRouteChanged,
    ResumeEndpointChanged,
    ForegroundEndpointChanged,
}

impl Scenario {
    fn verified_child_report(self) -> bool {
        self == Self::Verified || self.parent_defers_merge() || self.parent_evidence()
    }

    fn parent_defers_merge(self) -> bool {
        matches!(
            self,
            Self::ParentDefersMerge
                | Self::ParentResumes
                | Self::ResumeRepairRejected
                | Self::ResumeRouteChanged
                | Self::ResumeEndpointChanged
        )
    }

    fn parent_evidence(self) -> bool {
        matches!(self, Self::ParentCitesChild | Self::ParentMetadataOnly)
    }
}

#[derive(Default)]
struct ParentEvidenceSignal {
    ready: tokio::sync::Notify,
    evidence_id: OnceLock<String>,
    route_changed: AtomicBool,
    reject_repair: AtomicBool,
}

#[derive(Clone)]
struct ResearchModel(Scenario, Arc<ParentEvidenceSignal>);

struct BlockChildWeb;

#[async_trait::async_trait]
impl zen_agent_app::ToolUseInterceptor for BlockChildWeb {
    fn name(&self) -> &'static str {
        "fixture-child-web-block"
    }

    async fn pre_tool_use(
        &self,
        input: &zen_agent_app::PreToolUseHookInput,
    ) -> Result<zen_agent_app::PreToolUseDecision> {
        if input.tool_name == "native.web.search" {
            Ok(zen_agent_app::PreToolUseDecision::Block {
                reason_code: "fixture.web_blocked".into(),
                message: "Fixture rejected web use".into(),
            })
        } else {
            Ok(zen_agent_app::PreToolUseDecision::Allow)
        }
    }
}

struct RotatingCredentials {
    pool: Arc<fixture::RuntimePool>,
    rotate_on_resolve: bool,
}

#[async_trait::async_trait]
impl zen_agent_ports::CredentialPoolPort for RotatingCredentials {
    async fn resolve_secret(
        &self,
        request: zen_agent_ports::CredentialLookupRequest,
    ) -> Result<zen_agent_ports::ResolvedCredentialSecret> {
        use std::sync::atomic::Ordering;
        let secret = self.pool.resolve_secret(request).await?;
        if self.rotate_on_resolve {
            self.pool.configured.store(false, Ordering::SeqCst);
        }
        Ok(secret)
    }

    async fn get_metadata(
        &self,
        request: zen_agent_ports::CredentialLookupRequest,
    ) -> Result<Option<zen_agent_ports::CredentialMetadataSnapshot>> {
        self.pool.get_metadata(request).await
    }

    async fn list_metadata(
        &self,
        request: zen_agent_ports::CredentialReadinessQuery,
    ) -> Result<Vec<zen_agent_ports::CredentialMetadataSnapshot>> {
        self.pool.list_metadata(request).await
    }

    async fn readiness_snapshot(
        &self,
        request: zen_agent_ports::CredentialReadinessQuery,
    ) -> Result<zen_agent_ports::CredentialReadinessSnapshot> {
        self.pool.readiness_snapshot(request).await
    }
}

const URL: &str = "https://docs.rs/guide";
const SIBLING_URL: &str = "https://docs.rs/other-guide";
const QUOTE: &str = "北京时间";
const INVALID: &str = "UNVERIFIED_DRAFT_MARKER";

fn wire(name: &str) -> String {
    let names = [name.to_owned()];
    ToolNameProjectionSnapshot::build(EffectiveToolNamePolicy::ProviderSafeV1, &names)
        .unwrap()
        .wire_for_canonical(name)
        .unwrap()
        .to_owned()
}

fn tool(id: &str, name: &str, input: Value) -> ModelToolCall {
    ModelToolCall {
        tool_call_id: id.into(),
        tool_name: wire(name),
        arguments_json: input.to_string(),
    }
}

fn text(text: Value) -> ChatCompletionOutcome {
    ChatCompletionOutcome::FinalAssistantMessage {
        assistant_message: ModelMessage::assistant(text.to_string()),
    }
}

#[async_trait::async_trait]
impl ChatModelPort for ResearchModel {
    fn effective_output_limit(
        &self,
        _: Option<usize>,
        requested: Option<u32>,
    ) -> Result<Option<u32>> {
        Ok(match self.0 {
            Scenario::Verified | Scenario::ParentResumes => Some(requested.unwrap_or(256).min(256)),
            _ => requested,
        })
    }

    fn supports_bounded_attempts(&self) -> bool {
        true
    }
    fn tool_name_policy(&self) -> EffectiveToolNamePolicy {
        EffectiveToolNamePolicy::ProviderSafeV1
    }
    fn max_context_units(&self) -> Option<u32> {
        if self.1.reject_repair.load(Ordering::SeqCst) {
            Some(256)
        } else {
            Some(32768)
        }
    }
    fn model_label(&self) -> String {
        if self.0 == Scenario::ResumeRouteChanged && self.1.route_changed.load(Ordering::SeqCst) {
            "replacement".to_owned()
        } else {
            "configured".to_owned()
        }
    }

    fn research_route_fingerprint(&self) -> Result<Option<String>> {
        let replaced = matches!(
            self.0,
            Scenario::ResumeEndpointChanged | Scenario::ForegroundEndpointChanged
        ) && self.1.route_changed.load(Ordering::SeqCst);
        Ok(Some(
            if replaced { "endpoint-b" } else { "endpoint-a" }.into(),
        ))
    }

    async fn complete(&self, _: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        anyhow::bail!("research must use a bounded attempt")
    }

    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        _: &ModelAttemptContext,
        output_limit: u32,
    ) -> Result<ChatCompletionWithUsage> {
        if self.0 == Scenario::Verified {
            assert_eq!(
                output_limit, 256,
                "parent and child must honor the same route cap"
            );
        }
        let outputs = request
            .messages
            .iter()
            .filter(|m| m.role == ModelMessageRole::Tool)
            .map(|m| serde_json::from_str::<Value>(&m.content))
            .collect::<serde_json::Result<Vec<_>>>()?;
        let parent = request.messages[0]
            .content
            .starts_with("Parallel research:");
        let outcome = if request.messages[0]
            .content
            .starts_with("Resume parallel research:")
        {
            assert!(matches!(
                self.0,
                Scenario::ParentResumes | Scenario::ResumeRepairRejected
            ));
            assert_eq!(
                zen_agent_ports::current_model_route_scope()
                    .and_then(|scope| scope.profile_id)
                    .as_deref(),
                Some("requested-profile"),
                "resume must retain the foreground profile even outside its task-local scope"
            );
            let mut names: Vec<&str> = request
                .tools
                .iter()
                .map(|spec| spec.name.as_str())
                .collect();
            names.sort_unstable();
            let allowed = [wire("native.agent.list"), wire("native.agent.result")];
            let mut expected = allowed.iter().map(String::as_str).collect::<Vec<_>>();
            expected.sort_unstable();
            assert_eq!(names, expected);
            match outputs.as_slice() {
                [] if self.0 == Scenario::ResumeRepairRejected => {
                    // Only the citation repair sees a window too small for the reply.
                    self.1.reject_repair.store(true, Ordering::SeqCst);
                    text(json!({}))
                }
                [] => {
                    // Outlive the short initial lease. The configured renewal interval is
                    // longer, so a delayed first heartbeat would lose this assignment.
                    tokio::time::sleep(Duration::from_millis(2200)).await;
                    ChatCompletionOutcome::ToolCalls {
                        tool_calls: vec![tool("resume-list", "native.agent.list", json!({}))],
                    }
                }
                [listing] => {
                    let child = listing["children"][0]["child_id"]
                        .as_str()
                        .context("missing resumed child")?;
                    ChatCompletionOutcome::ToolCalls {
                        tool_calls: vec![tool(
                            "resume-result",
                            "native.agent.result",
                            json!({"child_id":child}),
                        )],
                    }
                }
                [_, result] => {
                    let page = &result["pages"][0];
                    assert!(page["content"]
                        .as_str()
                        .context("missing resume evidence")?
                        .starts_with(QUOTE));
                    text(
                        json!({"claims":[{"claim_id":"time","text":"The source uses Beijing time.",
                        "citations":[{"evidence_id":page["evidence_id"],"start_byte":0,"end_byte":QUOTE.len(),"quote":QUOTE}]}],
                        "conflicts":[],"gaps":[]}),
                    )
                }
                _ => anyhow::bail!("unplanned resume call"),
            }
        } else if parent {
            assert!(
                !(self.0 == Scenario::ForegroundEndpointChanged && !outputs.is_empty()),
                "a changed endpoint received the foreground research context"
            );
            if outputs.is_empty() {
                ChatCompletionOutcome::ToolCalls { tool_calls: ["first", "second"].into_iter().map(|id|
                    tool(id, "native.agent.spawn", json!({
                        "title": id, "task": format!("Test public research {id}"), "context": "",
                        "preset": "web_research", "include_domains": ["docs.rs"], "exclude_domains": ["private.docs.rs"]
                    }))).collect() }
            } else if self.0.parent_evidence() {
                self.parent_report_step(&request, &outputs).await?
            } else {
                assert_eq!(
                    outputs.iter().filter(|m| m["child_id"].is_string()).count(),
                    2
                );
                if self.0 == Scenario::Verified {
                    let ids: Vec<_> = request
                        .messages
                        .iter()
                        .filter_map(|m| m.tool_call_id.as_deref())
                        .collect();
                    assert_eq!(ids, ["first", "second"]);
                    assert_eq!(outputs[1]["state"], "RUNNING");
                    // The operator approved the second plan first. The model must
                    // still receive both receipts in the original tool-call order.
                    assert!(
                        outputs[0]["next_cursor"].as_i64().unwrap()
                            > outputs[1]["next_cursor"].as_i64().unwrap()
                    );
                }
                let gap = if self.0.parent_defers_merge() {
                    "PREMATURE_PARENT_DRAFT"
                } else {
                    "Await the child results."
                };
                text(json!({"claims":[],"conflicts":[],"gaps":[gap]}))
            }
        } else {
            assert!(request.messages[0]
                .content
                .contains("Bounded web research child"));
            let mut names: Vec<_> = request
                .tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect();
            names.sort_unstable();
            let repair = outputs.len() == 4 && request.tools.is_empty();
            let wire_tools = [wire("native.web.fetch"), wire("native.web.search")];
            for message in &request.messages {
                assert!(message
                    .tool_calls
                    .iter()
                    .all(|call| wire_tools.contains(&call.tool_name)));
                assert!(message
                    .tool_name
                    .as_ref()
                    .is_none_or(|name| wire_tools.contains(name)));
            }
            if !repair {
                assert_eq!(names, [wire("native.web.fetch"), wire("native.web.search")]);
            }
            let call = match outputs.len() {
                0 if self.0 == Scenario::ForbiddenTools => {
                    let name = if request.messages[1].content.contains("first") {
                        "native.agent.spawn"
                    } else {
                        "native.fs.read"
                    };
                    Some(tool("forged-tool", name, json!({})))
                }
                0 if self.0 == Scenario::OutsideDomain => Some(tool(
                    "foreign-domain",
                    "native.web.search",
                    json!({"query":"test","include_domains":["private.docs.rs"]}),
                )),
                0 if self.0 == Scenario::OverBudget => Some(tool(
                    "too-many-queries",
                    "native.web.search",
                    json!({"queries":["one","two","three","four"]}),
                )),
                1 if self.0 == Scenario::OutsideDomain => {
                    assert_eq!(outputs[0]["reason_code"], "research.source_out_of_scope");
                    anyhow::bail!("test fixture ends after checking the domain denial");
                }
                1 if self.0 == Scenario::OverBudget => {
                    assert_eq!(outputs[0]["reason_code"], "research.budget_exhausted");
                    anyhow::bail!("test fixture ends after checking the budget failure");
                }
                0 => Some(tool(
                    "search",
                    "native.web.search",
                    json!({"query":request.messages[1].content}),
                )),
                1 => Some(tool(
                    "extract",
                    "native.web.fetch",
                    json!({"urls":[if self.0 == Scenario::ParentCitesChild
                        && request.messages[1].content.contains("second") { SIBLING_URL } else { URL }],
                        "max_output_bytes":4096}),
                )),
                2 | 3 => {
                    let cursor = outputs.last().unwrap()["next_cursor"]
                        .as_str()
                        .with_context(|| {
                            format!("continuation unavailable: {:?}", outputs.last())
                        })?;
                    Some(tool(
                        if outputs.len() == 2 {
                            "page-1"
                        } else {
                            "page-2"
                        },
                        "native.web.fetch",
                        json!({"cursor":cursor,"max_output_bytes":4096}),
                    ))
                }
                4 => None,
                _ => panic!("unexpected child attempt"),
            };
            if let Some(call) = call {
                ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![call],
                }
            } else {
                let id = outputs[1]["pages"][0]["evidence_id"]
                    .as_str()
                    .context("the rendered extract must contain a verified evidence ID")?;
                let quote = if repair && self.0.verified_child_report() {
                    QUOTE
                } else {
                    INVALID
                };
                text(
                    json!({"claims":[{"claim_id":"time","text":"The source uses Beijing time.",
                    "citations":[{"evidence_id":id,"start_byte":0,"end_byte":QUOTE.len(),"quote":quote}]}],
                    "conflicts":[],"gaps":[]}),
                )
            }
        };
        Ok(ChatCompletionWithUsage {
            completion: ChatCompletionResult { outcome },
            usage: None,
        })
    }
}

impl ResearchModel {
    async fn parent_report_step(
        &self,
        request: &ChatCompletionRequest,
        outputs: &[Value],
    ) -> Result<ChatCompletionOutcome> {
        let metadata_only = self.0 == Scenario::ParentMetadataOnly;
        let child = outputs[0]["child_id"]
            .as_str()
            .context("missing first approved child")?;
        if outputs.len() == 2 {
            tokio::time::timeout(Duration::from_secs(15), self.1.ready.notified())
                .await
                .context("the approved child did not finish")?;
            return Ok(ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![tool(
                    "result",
                    "native.agent.result",
                    json!({
                        "child_id": child, "evidence_limit": if metadata_only { 0 } else { 1 }
                    }),
                )],
            });
        }
        assert_eq!(
            outputs[2]["untrusted_result"]["result"]["preset"],
            "web_research"
        );
        let id = if metadata_only {
            assert_eq!(outputs[2]["pages"], json!([]));
            if request.tools.is_empty() {
                return Ok(text(
                    json!({"claims":[],"conflicts":[],"gaps":["The evidence page was not delivered."]}),
                ));
            }
            self.1
                .evidence_id
                .get()
                .context("the fixture must have a valid but unseen identifier")?
                .as_str()
        } else {
            let page = &outputs[2]["pages"][0];
            let id = page["evidence_id"]
                .as_str()
                .context("the result tool must deliver an actual evidence page")?;
            assert!(page["content"]
                .as_str()
                .context("missing page bytes")?
                .starts_with(QUOTE));
            assert!(outputs[2]["generation"]
                .as_i64()
                .is_some_and(|generation| generation > 0));
            assert!(outputs[2]["result_ref"].is_string());
            if outputs.len() == 3 {
                return Ok(ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![tool(
                        "repeat-result",
                        "native.agent.result",
                        json!({"child_id": child}),
                    )],
                });
            }
            assert_eq!(outputs[2]["pages"], outputs[3]["pages"]);
            if outputs.len() == 4 {
                let sibling = outputs[1]["child_id"]
                    .as_str()
                    .context("missing sibling child")?;
                return Ok(ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![tool(
                        "sibling-result",
                        "native.agent.result",
                        json!({"child_id": sibling}),
                    )],
                });
            }
            let sibling_page = &outputs[4]["pages"][0];
            assert_eq!(page["url"], URL);
            assert_eq!(sibling_page["url"], SIBLING_URL);
            let sibling_id = sibling_page["evidence_id"]
                .as_str()
                .context("missing sibling evidence")?;
            let first_quote = format!("{QUOTE} 08:00");
            let second_quote = format!("{QUOTE} 09:00");
            return Ok(text(json!({"claims":[], "conflicts":[{
                "text":"The two sources report different times.", "citations":[
                    {"evidence_id":id,"start_byte":0,"end_byte":first_quote.len(),"quote":first_quote},
                    {"evidence_id":sibling_id,"start_byte":0,"end_byte":second_quote.len(),"quote":second_quote}
                ]}], "gaps":[]})));
        };
        Ok(text(
            json!({"claims":[{"claim_id":"time","text":"The source uses Beijing time.",
            "citations":[{"evidence_id":id,"start_byte":0,"end_byte":QUOTE.len(),"quote":QUOTE}]}],
            "conflicts":[],"gaps":[]}),
        ))
    }
}

async fn parent_scope(db: &mut SqliteConnection, lease: &ChildLease) -> Result<DelegationParent> {
    let (session, turn): (String, String) =
        sqlx::query_as("SELECT session_id, turn_id FROM tasks WHERE task_id=?")
            .bind(lease.parent_id.0.to_string())
            .fetch_one(&mut *db)
            .await?;
    Ok(DelegationParent {
        task_id: lease.parent_id.clone(),
        session_id: zen_agent_domain::SessionId(uuid::Uuid::parse_str(&session)?),
        turn_id: uuid::Uuid::parse_str(&turn)?,
        owner_id: lease.owner_id,
    })
}

async fn assert_scoped_child_evidence(
    store: &SqliteRuntimeStateStore,
    db: &mut SqliteConnection,
    lease: &ChildLease,
    sibling: &zen_agent_domain::TaskId,
) -> Result<()> {
    let parent = parent_scope(db, lease).await?;
    let child = lease.child_id.0.to_string();
    let now = time::OffsetDateTime::now_utc();
    let request = |now| ResearchResultEvidenceRequest {
        offset: 0,
        limit: 1,
        result_tool_call_id: "denied",
        now,
    };
    let mut foreign = parent.clone();
    foreign.owner_id = uuid::Uuid::new_v4();
    for (scope, time) in [
        (&foreign, now),
        (&parent, now + time::Duration::minutes(31)),
    ] {
        let error = store
            .project_research_result_evidence(scope, &lease.child_id, request(time))
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "subagent.not_found_or_forbidden");
    }
    sqlx::query(
        "UPDATE task_graph_edges SET parent_task_id=? WHERE parent_task_id=? AND child_task_id=?",
    )
    .bind(sibling.0.to_string())
    .bind(parent.task_id.0.to_string())
    .bind(&child)
    .execute(&mut *db)
    .await?;
    let indirect = store
        .project_research_result_evidence(&parent, &lease.child_id, request(now))
        .await
        .unwrap_err();
    assert_eq!(indirect.to_string(), "subagent.result_unavailable");
    sqlx::query(
        "UPDATE task_graph_edges SET parent_task_id=? WHERE parent_task_id=? AND child_task_id=?",
    )
    .bind(parent.task_id.0.to_string())
    .bind(sibling.0.to_string())
    .bind(&child)
    .execute(&mut *db)
    .await?;
    sqlx::query("UPDATE subagent_runs SET project_id='foreign-project' WHERE child_task_id=?")
        .bind(&child)
        .execute(&mut *db)
        .await?;
    let wrong_project = store
        .project_research_result_evidence(&parent, &lease.child_id, request(now))
        .await
        .unwrap_err();
    assert_eq!(wrong_project.to_string(), "subagent.result_unavailable");
    sqlx::query("UPDATE subagent_runs SET project_id=? WHERE child_task_id=?")
        .bind(&lease.project_id)
        .bind(&child)
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "UPDATE subagent_results SET sealed_generation=sealed_generation+1 WHERE child_task_id=?",
    )
    .bind(&child)
    .execute(&mut *db)
    .await?;
    let stale = store
        .project_research_result_evidence(&parent, &lease.child_id, request(now))
        .await
        .unwrap_err();
    assert_eq!(stale.to_string(), "subagent.result_unavailable");
    sqlx::query("UPDATE subagent_results SET sealed_generation=? WHERE child_task_id=?")
        .bind(lease.generation)
        .bind(&child)
        .execute(&mut *db)
        .await?;

    let sealed: String =
        sqlx::query_scalar("SELECT evidence_json FROM subagent_results WHERE child_task_id=?")
            .bind(&child)
            .fetch_one(&mut *db)
            .await?;
    sqlx::query("UPDATE subagent_results SET evidence_json=(SELECT evidence_json FROM subagent_results WHERE child_task_id=?) WHERE child_task_id=?")
        .bind(sibling.0.to_string()).bind(&child).execute(&mut *db).await?;
    let foreign_proof = store
        .project_research_result_evidence(&parent, &lease.child_id, request(now))
        .await
        .unwrap_err();
    assert_eq!(foreign_proof.to_string(), "subagent.result_unavailable");
    sqlx::query("UPDATE subagent_results SET evidence_json=? WHERE child_task_id=?")
        .bind(sealed)
        .bind(&child)
        .execute(&mut *db)
        .await?;

    let (call_id, output): (String, String) = sqlx::query_as(
        "SELECT tool_call_id, output_json FROM tool_calls WHERE task_id=?
           AND tool_call_id=(SELECT json_extract(evidence_json,'$[0].tool_call_id')
                              FROM subagent_results WHERE child_task_id=?)",
    )
    .bind(&child)
    .bind(&child)
    .fetch_one(&mut *db)
    .await?;
    let original: Value = serde_json::from_str(&output)?;
    let content = original["pages"][0]["content"]
        .as_str()
        .context("missing original evidence bytes")?;
    let tampered = content.replacen("北", "南", 1);
    assert_eq!(content.len(), tampered.len());
    assert_ne!(content, tampered);
    for (path, value) in [
        ("$.pages[0].offset_bytes", "1".to_owned()),
        ("$.pages[0].content", serde_json::to_string(&tampered)?),
        ("$.pages[0].citation.kind", "\"search_snippet\"".to_owned()),
    ] {
        sqlx::query(
            "UPDATE tool_calls SET output_json=json_set(?, ?, json(?)) WHERE tool_call_id=?",
        )
        .bind(&output)
        .bind(path)
        .bind(value)
        .bind(&call_id)
        .execute(&mut *db)
        .await?;
        let invalid = store
            .project_research_result_evidence(&parent, &lease.child_id, request(now))
            .await
            .unwrap_err();
        assert_eq!(invalid.to_string(), "subagent.invalid_result");
    }
    sqlx::query("UPDATE tool_calls SET output_json=? WHERE tool_call_id=?")
        .bind(output)
        .bind(call_id)
        .execute(&mut *db)
        .await?;

    sqlx::query(
        "UPDATE research_run_extract_origins SET url='https://docs.rs/cache-only' WHERE task_id=?",
    )
    .bind(&child)
    .execute(&mut *db)
    .await?;
    let without_origin = store
        .project_research_result_evidence(&parent, &lease.child_id, request(now))
        .await
        .unwrap_err();
    assert_eq!(without_origin.to_string(), "subagent.result_unavailable");
    sqlx::query("UPDATE research_run_extract_origins SET url=? WHERE task_id=?")
        .bind(URL)
        .bind(&child)
        .execute(&mut *db)
        .await?;

    let ended: i64 = sqlx::query_scalar("SELECT ended_at FROM research_runs WHERE task_id=?")
        .bind(&child)
        .fetch_one(&mut *db)
        .await?;
    sqlx::query("UPDATE research_runs SET ended_at=? WHERE task_id=?")
        .bind((now - time::Duration::hours(25)).unix_timestamp())
        .bind(&child)
        .execute(&mut *db)
        .await?;
    store.clean_research_evidence(now).await?;
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM research_run_evidence WHERE task_id=?")
            .bind(&child)
            .fetch_one(&mut *db)
            .await?;
    assert_eq!(
        count, 3,
        "cleanup must protect evidence while the root can merge"
    );
    let expired = store
        .project_research_result_evidence(&parent, &lease.child_id, request(now))
        .await
        .unwrap_err();
    assert_eq!(expired.to_string(), "subagent.result_unavailable");
    sqlx::query("UPDATE research_runs SET ended_at=? WHERE task_id=?")
        .bind(ended)
        .bind(&child)
        .execute(&mut *db)
        .await?;
    let registrations: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM research_parent_evidence WHERE child_task_id=?")
            .bind(child)
            .fetch_one(&mut *db)
            .await?;
    assert_eq!(
        registrations, 0,
        "denied projections must not register any pages"
    );
    Ok(())
}

#[derive(Default)]
struct SlowResumeHook {
    armed: AtomicBool,
    finished: AtomicBool,
}

#[async_trait::async_trait]
impl zen_agent_ports::HookLifecycleObserverPort for SlowResumeHook {
    async fn observe_lifecycle_event(
        &self,
        request: zen_agent_ports::HookLifecycleObservationRequest,
    ) -> Result<zen_agent_ports::HookLifecycleObservationSnapshot> {
        if request.lifecycle_event == zen_agent_domain::HookLifecycleEvent::AssistantTurnCompleted
            && self.armed.swap(false, Ordering::SeqCst)
        {
            // Cross a heartbeat tick after publication has closed the lease.
            tokio::time::sleep(Duration::from_millis(1100)).await;
            self.finished.store(true, Ordering::SeqCst);
        }
        Ok(
            zen_agent_ports::HookLifecycleObservationSnapshot::from_audit_events(
                request.lifecycle_event,
                vec![],
                0,
            ),
        )
    }
}

pub(super) async fn run_children(scenario: Scenario) -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let database =
        format!("sqlite://{}", tmp.path().join("execution.sqlite").display()).replace('\\', "/");
    let store = SqliteRuntimeStateStore::connect(&database).await?;
    let extract = |url, hour| {
        fixture::http::FixtureResponse::json(json!({
            "results":[{"url":url,"raw_content":format!("{QUOTE} {hour}:00 {}", "Public source text. ".repeat(650))}],
            "failed_results":[], "usage":{"credits":1}
        }))
    };
    let mut second_search = fixture::search_response();
    let (second_url, second_hour) = if scenario == Scenario::ParentCitesChild {
        let mut response: Value = serde_json::from_slice(&second_search.body)?;
        response["results"][0]["url"] = json!(SIBLING_URL);
        second_search = fixture::http::FixtureResponse::json(response);
        (SIBLING_URL, "09")
    } else {
        (URL, "08")
    };
    let http = fixture::http::TavilyFixture::start(vec![
        fixture::search_response(),
        extract(URL, "08"),
        second_search,
        extract(second_url, second_hour),
    ])?;
    let metadata = fixture::RuntimePool::ready();
    let pool = Arc::new(RotatingCredentials {
        pool: metadata.clone(),
        rotate_on_resolve: scenario == Scenario::CredentialRotation,
    });
    let mut profile = fixture::http::config(2097152).profile().clone();
    profile.research_workflow_enabled = true;
    let web = ValidatedWebConfig::try_from(&profile)?;
    let port = Arc::new(TavilyWebRetrieval::new_for_fixture(
        web.clone(),
        pool.clone(),
        &http.endpoint(),
    )?);
    let mut config = SubagentProfileConfig {
        enabled: true,
        research_enabled: true,
        ..Default::default()
    };
    let hook = Arc::new(SlowResumeHook::default());
    if scenario == Scenario::ParentResumes {
        config.lease_renew_secs = 1;
    }
    let builder = RuntimeBuilder::sqlite_defaults()
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .with_database_url(database.clone())
        .with_workspace_root(tmp.path().to_path_buf())
        .with_sqlite_runtime_state_store(store.clone())
        .with_credential_pool(pool.clone())
        .with_web_retrieval_deps(
            RuntimeWebRetrievalDeps::new(web, port, pool).with_immutable_research_fixture(),
        )
        .with_subagents(config.clone());
    let builder = if scenario == Scenario::BlockedHook {
        builder.with_tool_interceptor(Arc::new(BlockChildWeb))
    } else if scenario == Scenario::ParentResumes {
        builder
            .with_context_budget_policy(zen_agent_domain::ContextBudgetPolicy {
                max_context_units: Some(24_576),
                warn_context_percent: 65,
                critical_context_percent: 85,
                ..zen_agent_domain::ContextBudgetPolicy::legacy_default()
            })
            .with_hook_lifecycle_observer(hook.clone())
    } else {
        builder
    };
    let (builder, _) = builder.with_in_memory_policy_approval_for_test().await?;
    let evidence_ready = Arc::new(ParentEvidenceSignal::default());
    let app = builder
        .build_with_chat_model(ResearchModel(scenario, evidence_ready.clone()))
        .await?;
    let session = app.session().start_session().await?.session_id;
    let address = "127.0.0.1:12345".parse()?;
    let ingress = TrustedIngressContext::local_loopback_control_plane(address, Some(address))?
        .with_web_research_subagents()?;
    let parent_input = SubmitPromptInput {
        session_id: session.clone(),
        turn_id: None,
        prompt_text: "Research two public questions.".into(),
        skill_names: vec![],
    };
    let workers = async {
        let mut db = SqliteConnection::connect(&database).await?;
        let mut leases = Vec::new();
        let mut plans =
            tokio::time::timeout(Duration::from_secs(8), async {
                loop {
                    let ids: Vec<String> = sqlx::query_scalar(
                    "SELECT plan_id FROM delegated_task_plans WHERE state='drafted' ORDER BY rowid"
                ).fetch_all(&mut db).await?;
                    if ids.len() == 2 {
                        break Ok::<_, sqlx::Error>(ids);
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .context("both plans must be visible before the first review")??;
        if scenario == Scenario::ForegroundEndpointChanged {
            evidence_ready.route_changed.store(true, Ordering::SeqCst);
        }
        if scenario == Scenario::Verified {
            plans.reverse();
        }
        for plan_id in plans {
            assert_eq!(http.request_count(), 0);
            app.review_subagent_plan(ReviewDelegatedPlan {
                plan_id: DelegatedTaskPlanId(uuid::Uuid::parse_str(&plan_id)?),
                session_id: zen_agent_domain::SessionId(uuid::Uuid::parse_str(&session)?),
                owner_id: uuid::Uuid::nil(),
                decision: DelegatedTaskPlanDecision::Approve,
                review_reason: "fixture W2 approval".into(),
                now: time::OffsetDateTime::now_utc(),
            })
            .await?;
            let lease = zen_agent_ports::SubagentRunStorePort::claim_child(
                &store,
                ClaimChild {
                    worker: uuid::Uuid::new_v4(),
                    now: time::OffsetDateTime::now_utc(),
                    max_running: 2,
                    lease_secs: config.lease_secs.try_into()?,
                },
            )
            .await?
            .context("approved research child was not claimable")?;
            leases.push(lease);
        }
        if scenario.parent_evidence() {
            let lease = leases[0].clone();
            let sibling = leases[1].child_id.clone();
            let child_id = lease.child_id.0.to_string();
            for lease in leases.drain(..) {
                let state = app
                    .execute_delegated_child(&store, lease, &config, CancellationToken::new())
                    .await?;
                assert_eq!(state, SubagentState::Completed);
            }
            if scenario == Scenario::ParentCitesChild {
                assert_scoped_child_evidence(&store, &mut db, &lease, &sibling).await?;
            } else {
                let parent = parent_scope(&mut db, &lease).await?;
                let prepared = store
                    .project_research_result_evidence(
                        &parent,
                        &lease.child_id,
                        ResearchResultEvidenceRequest {
                            offset: 0,
                            limit: 1,
                            result_tool_call_id: "dropped-delivery",
                            now: time::OffsetDateTime::now_utc(),
                        },
                    )
                    .await?;
                assert_eq!(prepared.pages.len(), 1);
            }
            let id: String = sqlx::query_scalar(
                "SELECT json_extract(evidence_json, '$[0].evidence_id') FROM subagent_results WHERE child_task_id=?",
            ).bind(&child_id).fetch_one(&mut db).await?;
            evidence_ready
                .evidence_id
                .set(id)
                .expect("one child produces the projected evidence");
            evidence_ready.ready.notify_one();
        }
        Ok::<_, anyhow::Error>((db, leases))
    };
    let sessions = app.session();
    let outcome = tokio::try_join!(
        zen_agent_ports::with_model_route_scope(
            zen_agent_ports::ModelRouteScope {
                session_id: Some(session.clone()),
                project_id: None,
                profile_id: scenario
                    .parent_defers_merge()
                    .then(|| "requested-profile".to_owned()),
            },
            sessions.submit_prompt_from_ingress(parent_input, ingress),
        ),
        workers
    );
    if scenario == Scenario::ForegroundEndpointChanged {
        assert!(
            outcome.is_err(),
            "changed route must fail before the second call"
        );
        assert!(evidence_ready.route_changed.load(Ordering::SeqCst));
        let mut db = SqliteConnection::connect(&database).await?;
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM task_events
            WHERE event_kind='subagent.dispatch.committed'",
        )
        .fetch_one(&mut db)
        .await?;
        assert_eq!(count, 1, "only the first parent attempt may be charged");
        assert_eq!(http.request_count(), 0);
        return Ok(());
    }
    let (parent, children) = outcome?;
    let (mut db, leases) = children;
    if scenario.parent_defers_merge() {
        assert_eq!(
            parent.assistant_text,
            "Waiting for approved research tasks to finish."
        );
    }
    if scenario == Scenario::ParentCitesChild {
        assert!(
            parent.assistant_text.contains(&format!("{QUOTE} 08:00"))
                && parent.assistant_text.contains(&format!("{QUOTE} 09:00"))
                && parent.assistant_text.contains("## Conflicting evidence")
                && parent.assistant_text.contains("## Sources"),
            "parent did not publish a verified citation: {}",
            parent.assistant_text,
        );
        let registrations: Vec<(String, String)> = sqlx::query_as(
            "SELECT evidence_id, result_tool_call_id FROM research_parent_evidence WHERE parent_task_id=? ORDER BY result_tool_call_id",
        ).bind(&parent.task_id).fetch_all(&mut db).await?;
        assert_eq!(
            registrations[0],
            (
                evidence_ready.evidence_id.get().unwrap().clone(),
                "repeat-result".to_owned()
            )
        );
        assert_eq!(registrations.len(), 2);
        assert_eq!(registrations[1].1, "sibling-result");
        assert_ne!(registrations[0].0, registrations[1].0);
        let scope = DelegationParent {
            task_id: zen_agent_domain::TaskId(uuid::Uuid::parse_str(&parent.task_id)?),
            session_id: zen_agent_domain::SessionId(uuid::Uuid::parse_str(&parent.session_id)?),
            turn_id: uuid::Uuid::parse_str(&parent.turn_id)?,
            owner_id: uuid::Uuid::nil(),
        };
        store
            .reconcile_children(time::OffsetDateTime::now_utc(), true, true, false)
            .await?;
        let (state, reason): (String, Option<String>) =
            sqlx::query_as("SELECT state, close_reason FROM delegation_roots WHERE root_task_id=?")
                .bind(&parent.task_id)
                .fetch_one(&mut db)
                .await?;
        assert_eq!(
            (state.as_str(), reason.as_deref()),
            ("CLOSED", Some("subagent.merge_completed"))
        );
        let children = store.list_subagents(&scope).await?.children;
        assert_eq!(children.len(), 2);
        let child = &children[0].child_id;
        assert!(store
            .read_subagent_result(&scope, child, 0, 4096)
            .await?
            .body
            .contains(QUOTE));
        let other_turn = DelegationParent {
            turn_id: uuid::Uuid::new_v4(),
            ..scope
        };
        assert!(store
            .read_subagent_result(&other_turn, child, 0, 4096)
            .await
            .is_err());
    } else if scenario == Scenario::ParentMetadataOnly {
        assert!(
            !parent.assistant_text.contains(QUOTE),
            "{}",
            parent.assistant_text
        );
        assert!(
            parent
                .assistant_text
                .contains("The evidence page was not delivered."),
            "{}",
            parent.assistant_text
        );
        let deliveries: Vec<String> = sqlx::query_scalar(
            "SELECT result_tool_call_id FROM research_parent_evidence WHERE parent_task_id=?",
        )
        .bind(&parent.task_id)
        .fetch_all(&mut db)
        .await?;
        assert_eq!(deliveries, ["dropped-delivery"]);
    }
    for mut lease in leases {
        let child = lease.child_id.0.to_string();
        metadata
            .configured
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if scenario == Scenario::Expired {
            sqlx::query("UPDATE subagent_runs SET deadline_us=0 WHERE child_task_id=?")
                .bind(&child)
                .execute(&mut db)
                .await?;
            lease.deadline_us = 0;
        }
        let state = app
            .execute_delegated_child(&store, lease, &config, CancellationToken::new())
            .await?;
        let tool_receipts: Vec<(String, String, Option<String>)> = sqlx::query_as(
            "SELECT tool_name, lifecycle_state, output_json FROM tool_calls WHERE task_id=? ORDER BY created_at",
        ).bind(&child).fetch_all(&mut db).await?;
        let approvals: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM approval_requests WHERE task_id=?")
                .bind(&child)
                .fetch_one(&mut db)
                .await?;
        assert_eq!(approvals, 0);
        let ended: Option<bool> =
            sqlx::query_scalar("SELECT ended_at IS NOT NULL FROM research_runs WHERE task_id=?")
                .bind(&child)
                .fetch_optional(&mut db)
                .await?;
        let steps: i64 = sqlx::query_scalar("SELECT consumed FROM subagent_budget_reservations WHERE child_task_id=? AND dimension='model_steps'")
            .bind(&child).fetch_one(&mut db).await?;
        if scenario == Scenario::Verified {
            let output: i64 = sqlx::query_scalar(
                "SELECT consumed FROM subagent_budget_reservations WHERE child_task_id=? AND dimension='output_tokens'",
            )
            .bind(&child)
            .fetch_one(&mut db)
            .await?;
            assert_eq!(output, steps * 256);
        }
        if scenario == Scenario::Expired {
            assert_eq!(state, SubagentState::Canceled);
            assert_eq!(steps, 0);
            assert!(tool_receipts.is_empty() && ended.is_none());
            continue;
        }
        if !scenario.verified_child_report() {
            assert_eq!(state, SubagentState::Failed, "{tool_receipts:?}");
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM subagent_results WHERE child_task_id=?)",
            )
            .bind(&child)
            .fetch_one(&mut db)
            .await?;
            assert!(!exists);
            match scenario {
                Scenario::InvalidReport => assert_eq!(steps, 6),
                Scenario::ForbiddenTools | Scenario::BlockedHook => {
                    assert_eq!(steps, 1);
                    assert!(tool_receipts.is_empty());
                }
                Scenario::OverBudget | Scenario::OutsideDomain => {
                    assert_eq!(steps, 2);
                    assert_eq!(tool_receipts.len(), 1);
                    let output: Value =
                        serde_json::from_str(tool_receipts[0].2.as_deref().unwrap())?;
                    let reason = if scenario == Scenario::OverBudget {
                        "research.budget_exhausted"
                    } else {
                        "research.source_out_of_scope"
                    };
                    assert_eq!(output["reason_code"], reason);
                    assert_eq!(output["dispatched"], false);
                }
                Scenario::CredentialRotation => {
                    assert_eq!(steps, 1);
                    let web_units: i64 = sqlx::query_scalar("SELECT consumed FROM subagent_budget_reservations WHERE child_task_id=? AND dimension='web_units'")
                        .bind(&child).fetch_one(&mut db).await?;
                    assert_eq!(web_units, 0);
                    assert_eq!(tool_receipts.len(), 1);
                    let output: Value =
                        serde_json::from_str(tool_receipts[0].2.as_deref().unwrap())?;
                    assert_eq!(output["reason_code"], "web.credential_missing");
                    assert_eq!(output["dispatched"], false);
                }
                Scenario::Verified
                | Scenario::ParentCitesChild
                | Scenario::ParentMetadataOnly
                | Scenario::ParentDefersMerge
                | Scenario::ParentResumes
                | Scenario::ResumeRepairRejected
                | Scenario::ResumeRouteChanged
                | Scenario::ForegroundEndpointChanged
                | Scenario::ResumeEndpointChanged
                | Scenario::Expired => unreachable!(),
            }
            assert_eq!(
                ended,
                Some(true),
                "terminal failure must close the child research run"
            );
            continue;
        }
        assert_eq!(ended, Some(true));
        assert_eq!(
            state,
            SubagentState::Completed,
            "approved research child must run; tools: {tool_receipts:?}"
        );
        let (body, sources, sealed_evidence): (String, String, String) = sqlx::query_as(
            "SELECT body_json,sources_json,evidence_json FROM subagent_results WHERE child_task_id=?",
        )
        .bind(&child)
        .fetch_one(&mut db)
        .await?;
        assert!(body.contains(QUOTE) && !body.contains(INVALID), "{body}");
        assert_eq!(serde_json::from_str::<Value>(&sources)?, json!([URL]));
        let cited: String = sqlx::query_scalar(
            "SELECT e.reference_json FROM research_run_evidence e JOIN tool_calls c
               ON c.task_id = e.task_id AND c.tool_call_id = e.call_id
             WHERE e.task_id = ? AND json_extract(e.reference_json, '$.offset_bytes') = 0
               AND c.lifecycle_state = 'SUCCEEDED' AND c.tool_name = 'native.web.fetch'",
        )
        .bind(&child)
        .fetch_one(&mut db)
        .await?;
        assert_eq!(
            serde_json::from_str::<Vec<zen_agent_ports::ResearchEvidenceRef>>(&sealed_evidence)?,
            vec![serde_json::from_str::<zen_agent_ports::ResearchEvidenceRef>(&cited)?],
            "the child result must seal only the evidence that the verified report cites"
        );
        let evidence: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM research_run_evidence WHERE task_id=?")
                .bind(&child)
                .fetch_one(&mut db)
                .await?;
        assert_eq!(evidence, 3);
        let calls: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM tool_calls WHERE task_id=? AND lifecycle_state='SUCCEEDED'",
        )
        .bind(&child)
        .fetch_one(&mut db)
        .await?;
        assert_eq!(calls, 4);
        assert_eq!(steps, 6);
    }
    if scenario.parent_defers_merge() {
        let now = time::OffsetDateTime::now_utc();
        store.reconcile_children(now, true, true, false).await?;
        let requests: Vec<String> =
            sqlx::query_scalar("SELECT state FROM subagent_resume_requests WHERE root_task_id=?")
                .bind(&parent.task_id)
                .fetch_all(&mut db)
                .await?;
        assert_eq!(requests, ["PENDING"]);
        if scenario != Scenario::ParentDefersMerge {
            let resume = store
                .claim_research_resume(ClaimResearchResume {
                    worker: uuid::Uuid::new_v4(),
                    now: time::OffsetDateTime::now_utc(),
                    lease_secs: 2,
                })
                .await?
                .context("missing resume lease")?;
            if matches!(
                scenario,
                Scenario::ResumeRouteChanged | Scenario::ResumeEndpointChanged
            ) {
                evidence_ready.route_changed.store(true, Ordering::SeqCst);
                let task_id = resume.task_id.0.to_string();
                let error = app
                    .execute_research_resume(resume, CancellationToken::new())
                    .await
                    .expect_err("a replacement route cannot resume the original research");
                assert_eq!(error.to_string(), "subagent.research_scope_changed");
                let dispatches: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM task_events
                    WHERE task_id=? AND event_kind='subagent.dispatch.committed'",
                )
                .bind(task_id)
                .fetch_one(&mut db)
                .await?;
                assert_eq!(dispatches, 0);
                assert_eq!(http.request_count(), 4);
                return Ok(());
            }
            if scenario == Scenario::ResumeRepairRejected {
                let task_id = resume.task_id.0.to_string();
                let error = app
                    .execute_research_resume(resume, CancellationToken::new())
                    .await
                    .expect_err("a rejected repair cannot publish a report");
                assert_eq!(error.to_string(), "envelope_invalid");
                let failed: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM runtime_events WHERE event_kind='TaskStateChanged'
                     AND json_extract(payload_json,'$.task_id')=?
                     AND json_extract(payload_json,'$.to_state')='FAILED'",
                )
                .bind(task_id)
                .fetch_one(&mut db)
                .await?;
                assert_eq!(failed, 1);
                return Ok(());
            }
            hook.armed.store(true, Ordering::SeqCst);
            let result = app
                .execute_research_resume(resume.clone(), CancellationToken::new())
                .await?;
            assert!(
                hook.finished.load(Ordering::SeqCst),
                "completion hook was dropped"
            );
            assert!(
                result.assistant_text.contains(QUOTE),
                "{}",
                result.assistant_text
            );
            assert!(result.assistant_text.contains("## Sources"));
            let guards: Vec<String> = sqlx::query_scalar(
                "SELECT payload_json FROM runtime_events WHERE session_id=?
                 AND event_kind='ContextFinalGuardEvaluated' AND json_extract(payload_json,'$.task_id')=?",
            )
            .bind(&result.session_id)
            .bind(&result.task_id)
            .fetch_all(&mut db)
            .await?;
            assert!(guards.len() >= 2, "resume includes a tool exchange");
            for guard in guards {
                let guard: Value = serde_json::from_str(&guard)?;
                // Workspace window and percentages apply to every resumed send.
                assert_eq!(guard["hard_input_limit_units"], 20_326);
                let evidence = &guard["context_control_evidence_v2"];
                assert_eq!(evidence["budget"]["output_limit_units"], 256);
                assert_eq!(evidence["budget"]["output_reserve_units"], 512);
                assert_eq!(
                    evidence["budget"]["output_reserve_source"],
                    "minimum_reserve"
                );
                assert!(evidence["recall"].is_null());
            }
            let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runtime_events WHERE session_id=?
                AND event_kind='AssistantTurnCompleted' AND json_extract(payload_json,'$.task_id')=?")
                .bind(&result.session_id).bind(&result.task_id).fetch_one(&mut db).await?;
            assert_eq!(count, 1);
            let state: String = sqlx::query_scalar(
                "SELECT state FROM subagent_resume_requests WHERE resume_task_id=?",
            )
            .bind(&result.task_id)
            .fetch_one(&mut db)
            .await?;
            assert_eq!(state, "COMPLETED");
            let spawned: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM delegated_task_plans WHERE parent_task_id=?",
            )
            .bind(&result.task_id)
            .fetch_one(&mut db)
            .await?;
            assert_eq!(spawned, 0);
        }
    }
    let expected_requests =
        if scenario.verified_child_report() || scenario == Scenario::InvalidReport {
            4
        } else {
            0
        };
    assert_eq!(http.request_count(), expected_requests);
    for request in http
        .requests()
        .iter()
        .filter(|request| request.path == "/search")
    {
        assert_eq!(request.body["include_domains"], json!(["docs.rs"]));
        assert_eq!(request.body["exclude_domains"], json!(["private.docs.rs"]));
    }
    Ok(())
}
