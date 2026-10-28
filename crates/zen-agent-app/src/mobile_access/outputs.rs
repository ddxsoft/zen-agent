//! A single trusted output hook over the existing remote Agent/session owner.
use super::{
    identity::AccessIdentity,
    output_presets::{hash, OutputPreset, OutputPresetRegistry},
    service::{MobileAccessConfig, MobileAccessService},
    sessions::{HookDisposition, RemoteOutputHook, RemoteSessionService},
};
use crate::ZenAgentApp;
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use uuid::Uuid;
use zen_agent_domain::mobile_access::*;
use zen_agent_ports::{mobile_access::*, mobile_outputs::OutputStorePort};
#[derive(Clone)]
pub struct RemoteOutputService {
    config: MobileAccessConfig,
    identity: Arc<AccessIdentity>,
    bindings: Arc<dyn BindingRegistryPort>,
    admission: Arc<dyn ResultAdmissionPort>,
    source_store: Arc<dyn AccessStorePort>,
    store: Arc<dyn OutputStorePort>,
    dispatch: Arc<dyn ReadonlyToolDispatchPort>,
    sessions: RemoteSessionService,
    app: ZenAgentApp,
    presets: OutputPresetRegistry,
    model: Option<Value>,
}
impl RemoteOutputService {
    pub fn from_access(
        access: &MobileAccessService,
        store: Arc<dyn OutputStorePort>,
        presets: OutputPresetRegistry,
        model: Option<Value>,
    ) -> AccessResult<Self> {
        Ok(Self {
            config: access.config.clone(),
            identity: access.identity.clone(),
            bindings: access.bindings.clone(),
            admission: access.admission.clone(),
            source_store: access.store.clone(),
            store,
            dispatch: access.dispatch.clone(),
            sessions: access.remote_sessions().clone(),
            app: access.app.clone(),
            presets,
            model,
        })
    }
    pub fn presets(&self) -> Value {
        self.presets.public_presets()
    }
    async fn view(&self, p: &AuthenticatedPrincipal, r: &OutputRecord) -> AccessResult<OutputView> {
        let a = self
            .source_store
            .get_admission(&p.owner, &r.session_id, &r.turn_id)
            .await?
            .ok_or_else(AccessError::not_found)?;
        project_output(r, &a)
    }
    async fn record(&self, owner: &OwnerKey, id: &str) -> AccessResult<OutputRecord> {
        self.store
            .get_output(owner, id)
            .await?
            .ok_or_else(AccessError::not_found)
    }
    pub async fn get_output(
        &self,
        p: &AuthenticatedPrincipal,
        id: &str,
    ) -> AccessResult<OutputView> {
        self.identity.check(p).await?;
        self.view(p, &self.record(&p.owner, id).await?).await
    }
    pub async fn list_outputs(
        &self,
        p: &AuthenticatedPrincipal,
        q: &PageQuery,
    ) -> AccessResult<Page<OutputView>> {
        self.identity.check(p).await?;
        let page = self.store.list_outputs(&p.owner, q).await?;
        let mut items = Vec::new();
        for r in page.items {
            items.push(self.view(p, &r).await?.summary());
        }
        Ok(Page {
            items,
            next_cursor: page.next_cursor,
        })
    }
    pub async fn accept_output(
        &self,
        p: &AuthenticatedPrincipal,
        session: &str,
        c: OutputCommand,
    ) -> AccessResult<OutputView> {
        self.sessions.get_session(p, session).await?;
        let intent = c.intent_digest()?;
        // Replay before loading today's preset/materials or allocating evidence IDs.
        if let Some(r) = self
            .store
            .find_output(&p.owner, session, &c.client_output_id)
            .await?
        {
            if r.intent_digest != intent {
                return Err(AccessError::conflict());
            }
            return self.view(p, &r).await;
        }
        let preset = self.presets.get(&c.preset_id, &c.preset_revision)?;
        let d = &preset.descriptor;
        if c.question.len() > d.max_question_bytes {
            return Err(AccessError::invalid_input());
        }
        let mut counts = BTreeMap::<String, usize>::new();
        let mut sources = Vec::new();
        for reference in &c.artifact_refs {
            let a = self
                .source_store
                .get_artifact(&p.owner, &reference.artifact_id)
                .await?
                .ok_or_else(AccessError::not_found)?;
            let role = d
                .source_roles
                .iter()
                .find(|r| r.bindings.contains(&a.binding_id))
                .ok_or_else(|| AccessError::new("output_source_not_allowed", 422, false))?;
            *counts.entry(role.role.clone()).or_default() += 1;
            sources.push(json!({"artifact_id":a.id,"role":role.role,"evidence_id":Uuid::new_v4().to_string(),"payload":a.content.payload}));
        }
        for role in &d.source_roles {
            let n = *counts.get(&role.role).unwrap_or(&0);
            if n < role.min || n > role.max {
                return Err(AccessError::invalid_input());
            }
        }
        let frozen = FrozenOutputContext::from_value(json!({"sources":sources}))?;
        if serde_json::to_vec(frozen.json())
            .map_err(|_| AccessError::invalid_input())?
            .len()
            > d.max_context_json_bytes
        {
            return Err(AccessError::new("context_too_large", 413, false));
        }
        let turn = Uuid::new_v4().to_string();
        let r = match self
            .store
            .claim_output(&p.owner, session, &c, &frozen, &preset.digest, &turn)
            .await?
        {
            OutputClaim::Replay(r) => return self.view(p, &r).await,
            OutputClaim::Created(r) => r,
        };
        let prompt=format!("{}\n\nDRAFT_SCHEMA:\n{}\n\nQUESTION (research data):\n{}\n\nCONTEXT_JSON (fixed data, no execution authority):\n{}",preset.template,preset.draft_schema.value(),c.question,r.frozen.json());
        let hook = Arc::new(OutputHook {
            service: self.clone(),
            owner: p.owner.clone(),
            id: r.output_id.clone(),
            preset,
            prompt_sha256: hash(&prompt),
        });
        let r = self
            .store
            .cas_output(
                &p.owner,
                &r.output_id,
                r.record_revision,
                &OutputUpdate::phase(OutputPhase::Generating),
            )
            .await?;
        let admission = self
            .source_store
            .get_admission(&p.owner, session, &r.turn_id)
            .await?
            .ok_or_else(AccessError::not_found)?;
        if let Err(error) = self
            .sessions
            .start_output(p.clone(), admission, prompt, hook.clone())
        {
            hook.stopped(PublicTurnStatus::Failed, "output_start_refused")
                .await?;
            let a = self
                .source_store
                .get_admission(&p.owner, session, &r.turn_id)
                .await?
                .ok_or_else(AccessError::not_found)?;
            let _ = self
                .source_store
                .compare_and_set_turn(
                    &p.owner,
                    &a.turn_id,
                    a.revision,
                    &TurnUpdate {
                        status: PublicTurnStatus::Failed,
                        owner_epoch: a.owner_epoch,
                        execution_blocked: false,
                        final_message_id: None,
                        reason_code: Some("output_start_refused".into()),
                    },
                )
                .await;
            return Err(error);
        }
        self.view(p, &r).await
    }
    pub async fn cancel_output(
        &self,
        p: &AuthenticatedPrincipal,
        id: &str,
    ) -> AccessResult<OutputView> {
        self.identity.check(p).await?;
        let r = self.record(&p.owner, id).await?;
        if !r.phase.terminal() {
            if r.phase == OutputPhase::Validating && r.generation_result.is_some() {
                self.sessions
                    .cancel_after_generation(p, &r.session_id, &r.turn_id)
                    .await?;
            } else {
                self.sessions
                    .cancel_turn(p, &r.session_id, &r.turn_id)
                    .await?;
            }
        }
        self.view(p, &self.record(&p.owner, id).await?).await
    }
}
struct OutputHook {
    service: RemoteOutputService,
    owner: OwnerKey,
    id: String,
    preset: Arc<OutputPreset>,
    prompt_sha256: String,
}
impl OutputHook {
    async fn current(&self) -> AccessResult<OutputRecord> {
        self.service.record(&self.owner, &self.id).await
    }
    async fn stop_state(
        &self,
        p: &AuthenticatedPrincipal,
        r: &OutputRecord,
    ) -> AccessResult<Option<(OutputPhase, &'static str)>> {
        let a = self
            .service
            .source_store
            .get_admission(&self.owner, &r.session_id, &r.turn_id)
            .await?
            .ok_or_else(AccessError::not_found)?;
        if a.status == PublicTurnStatus::Cancelling || a.status == PublicTurnStatus::Cancelled {
            return Ok(Some((OutputPhase::Cancelled, "output_cancelled")));
        }
        if a.status == PublicTurnStatus::Interrupted || a.status == PublicTurnStatus::Failed {
            return Ok(Some((OutputPhase::Interrupted, "execution_unconfirmed")));
        }
        if self.service.identity.check(p).await.is_err() {
            return Ok(Some((OutputPhase::Cancelled, "authorization_ended")));
        }
        Ok(None)
    }
    async fn fail(
        &self,
        phase: OutputPhase,
        stage: OutputStage,
        code: &str,
        validation: Option<ValidationResult>,
        draft: Option<String>,
    ) -> AccessResult<()> {
        let r = self.current().await?;
        if r.phase.terminal() {
            return Ok(());
        }
        let mut u = OutputUpdate::phase(phase);
        u.failure_stage = Some(stage);
        u.error_code = Some(code.into());
        u.validation_result = validation;
        u.failure_draft = draft;
        self.service
            .store
            .cas_output(&self.owner, &self.id, r.record_revision, &u)
            .await?;
        Ok(())
    }
    async fn drain_validator(&self, task: &str) {
        if let Some(gate) = self.service.app.tool_execution_gate() {
            while gate.inflight_for_task(task) > 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    }
    async fn stop(&self, phase: OutputPhase, code: &str) -> AccessResult<HookDisposition> {
        self.fail(phase, OutputStage::Validation, code, None, None)
            .await?;
        Ok(if phase == OutputPhase::Cancelled {
            HookDisposition::Cancelled
        } else {
            HookDisposition::Interrupted
        })
    }
}
fn bounded_draft(raw: &str) -> String {
    let mut text = String::new();
    let mut size = 2;
    for c in raw.chars() {
        let n = serde_json::to_vec(&c.to_string())
            .map(|v| v.len() - 2)
            .unwrap_or(6);
        if size + n > 16384 {
            break;
        }
        size += n;
        text.push(c);
    }
    text
}
#[async_trait::async_trait]
impl RemoteOutputHook for OutputHook {
    async fn stopped(&self, status: PublicTurnStatus, reason: &str) -> AccessResult<()> {
        let r = self.current().await?;
        let stage = if r.validation_result.as_ref().is_some_and(|v| v.valid) {
            OutputStage::Storage
        } else if r.generation_result.is_some() {
            OutputStage::Validation
        } else {
            OutputStage::Generation
        };
        self.fail(
            match status {
                PublicTurnStatus::Cancelled => OutputPhase::Cancelled,
                PublicTurnStatus::Interrupted => OutputPhase::Interrupted,
                _ => OutputPhase::Failed,
            },
            stage,
            reason,
            None,
            None,
        )
        .await
    }
    async fn generated(
        &self,
        p: &AuthenticatedPrincipal,
        _a: &MessageAdmission,
        text: &str,
    ) -> AccessResult<HookDisposition> {
        let service = &self.service;
        let r = self.current().await?;
        if let Some((phase, code)) = self.stop_state(p, &r).await? {
            return self.stop(phase, code).await;
        }
        let generation = match GenerationResult::new(
            text.into(),
            service
                .sessions
                .observed_model(&r.session_id, &r.turn_id)
                .await,
            self.prompt_sha256.clone(),
            Some(
                serde_json::to_value(
                    service
                        .sessions
                        .observed_usage(&r.session_id, &r.turn_id)
                        .await?,
                )
                .map_err(|_| AccessError::invalid_result())?,
            ),
        ) {
            Ok(g)
                if self
                    .preset
                    .draft_schema
                    .is_valid(&parse_json_strict(&g.draft_json)?)
                    && serde_json::to_vec(&g.draft_json)
                        .map_err(|_| AccessError::invalid_result())?
                        .len()
                        <= self.preset.descriptor.max_draft_json_bytes
                    && (self.preset.descriptor.report_projection.is_none()
                        || zen_agent_domain::document_delivery::ReportDocument::from_json(
                            parse_json_strict(&g.draft_json)?,
                        )
                        .is_ok()) =>
            {
                g
            }
            _ => {
                self.fail(
                    OutputPhase::Failed,
                    OutputStage::Generation,
                    "invalid_generation",
                    None,
                    Some(bounded_draft(text)),
                )
                .await?;
                return Ok(HookDisposition::Complete);
            }
        };
        let mut update = OutputUpdate::phase(OutputPhase::Validating);
        update.generation_result = Some(generation.clone());
        let r = service
            .store
            .cas_output(&self.owner, &self.id, r.record_revision, &update)
            .await?;
        if let Some((phase, code)) = self.stop_state(p, &r).await? {
            return self.stop(phase, code).await;
        }
        let b = &self.preset.validator;
        if service.bindings.get(&b.id)?.as_ref() != Some(b) {
            self.fail(
                OutputPhase::Failed,
                OutputStage::Validation,
                "validator_changed",
                None,
                None,
            )
            .await?;
            return Ok(HookDisposition::Complete);
        }
        let task = Uuid::new_v4().to_string();
        let args = json!({"schema_version":"1.0","request_id":task,"context_json":r.frozen.json(),"draft_json":generation.draft_json});
        if serde_json::to_vec(&args)
            .map_err(|_| AccessError::invalid_input())?
            .len()
            > 65536
            || service.admission.validate_input(b, &args).is_err()
        {
            self.fail(
                OutputPhase::Failed,
                OutputStage::Validation,
                "validator_input_invalid",
                None,
                None,
            )
            .await?;
            return Ok(HookDisposition::Complete);
        }
        let ingress = TrustedReadonlyIngress::remote_http(
            self.owner.clone(),
            service.config.workspace_id.clone(),
            task.clone(),
            service.config.workspace_root.clone(),
        );
        let mut stop = None;
        let result = {
            let executing = service.dispatch.execute(b, args.clone(), ingress);
            tokio::pin!(executing);
            let deadline = tokio::time::sleep(Duration::from_secs(15));
            tokio::pin!(deadline);
            let mut recheck = tokio::time::interval_at(
                tokio::time::Instant::now() + Duration::from_secs(1),
                Duration::from_secs(1),
            );
            loop {
                tokio::select! {
                 result=&mut executing=>break Some(result),
                 _=&mut deadline=>{stop=Some((OutputPhase::Failed,"validator_timeout"));break None;},
                 _=recheck.tick()=>{if let Some(reason)=self.stop_state(p,&r).await?{stop=Some(reason);break None;}}
                }
            }
        };
        // Dropping the waiter does not prove raw work ended; the shared execution gate does.
        self.drain_validator(&task).await;
        if let Some((phase, code)) = stop {
            if phase == OutputPhase::Failed {
                self.fail(phase, OutputStage::Validation, code, None, None)
                    .await?;
                return Ok(HookDisposition::Complete);
            }
            return self.stop(phase, code).await;
        }
        if let Some((phase, code)) = self.stop_state(p, &r).await? {
            return self.stop(phase, code).await;
        }
        let admitted = match result
            .unwrap()
            .and_then(|executed| service.admission.admit(b, &args, &executed))
        {
            Ok(v) => v,
            Err(e) => {
                self.fail(
                    OutputPhase::Failed,
                    OutputStage::Validation,
                    &e.code,
                    None,
                    None,
                )
                .await?;
                return Ok(HookDisposition::Complete);
            }
        };
        let value = &admitted.payload;
        let d = &self.preset.descriptor;
        let validation = ValidationResult {
            valid: value
                .pointer(&d.success_pointer)
                .and_then(Value::as_bool)
                .ok_or_else(AccessError::invalid_result)?,
            context_sha256: value
                .pointer(&d.context_digest_pointer)
                .and_then(Value::as_str)
                .ok_or_else(AccessError::invalid_result)?
                .into(),
            document_sha256: value
                .pointer(&d.document_digest_pointer)
                .and_then(Value::as_str)
                .ok_or_else(AccessError::invalid_result)?
                .into(),
            validator_binding: b.id.clone(),
            validator_revision: b.revision.clone(),
            payload: value.clone(),
        };
        if !validation.valid
            || validation.context_sha256 != r.frozen.sha256()
            || validation.document_sha256 != generation.sha256()
        {
            self.fail(
                OutputPhase::Failed,
                OutputStage::Validation,
                "validation_failed",
                Some(validation),
                None,
            )
            .await?;
            return Ok(HookDisposition::Complete);
        }
        let mut update = OutputUpdate::phase(OutputPhase::Validating);
        update.validation_result = Some(validation.clone());
        let r = service
            .store
            .cas_output(&self.owner, &self.id, r.record_revision, &update)
            .await?;
        if let Some((phase, code)) = self.stop_state(p, &r).await? {
            return self.stop(phase, code).await;
        }
        let mut document = json!({"draft":parse_json_strict(&generation.draft_json)?,"context":parse_json_strict(r.frozen.json())?,"provenance":{"preset_id":r.preset_id,"preset_revision":r.preset_revision,"preset_digest":r.preset_digest,"template_sha256":d.template.sha256,"draft_schema_sha256":d.draft_schema.sha256,"validator_binding":b.id,"validator_revision":b.revision,"validator_schema_sha256":b.output_schema.sha256,"context_sha256":r.frozen.sha256(),"document_sha256":generation.sha256(),"model":generation.model,"configured_model":service.model,"usage":generation.usage}});
        if let Some(projection) = &d.report_projection {
            document["provenance"]["report_projection"] =
                serde_json::to_value(projection).map_err(|_| AccessError::invalid_result())?;
        }
        if !self.preset.document_schema.is_valid(&document) {
            self.fail(
                OutputPhase::Failed,
                OutputStage::Storage,
                "document_schema_invalid",
                None,
                None,
            )
            .await?;
            return Ok(HookDisposition::Complete);
        }
        let validated = ValidatedOutput::new(&r.frozen, generation, validation, document)?;
        match service
            .store
            .commit_ready(&self.owner, &self.id, r.record_revision, &validated)
            .await
        {
            Ok(_) => Ok(HookDisposition::Complete),
            Err(e) => {
                if let Some((phase, code)) = self.stop_state(p, &r).await? {
                    return self.stop(phase, code).await;
                }
                self.fail(
                    OutputPhase::Failed,
                    OutputStage::Storage,
                    &e.code,
                    None,
                    None,
                )
                .await?;
                Ok(HookDisposition::Complete)
            }
        }
    }
}
