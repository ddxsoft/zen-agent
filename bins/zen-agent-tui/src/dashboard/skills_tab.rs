use super::{
    redact_dashboard_metadata, DashboardState, DashboardTab, DashboardTabPanel, TabAction,
};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillsIntent {
    RefreshCatalog {
        refresh: bool,
    },
    PreviewRecommendation {
        workspace_id: String,
        prompt_preview: String,
        active_skill_names: Vec<String>,
    },
    PreviewFocus {
        workspace_id: String,
        skill_name: String,
        active_skill_names: Vec<String>,
    },
    AttachDirect {
        session_id: String,
        skill_name: String,
    },
    Preview {
        session_id: String,
        skill_name: String,
    },
    ResolveProposal {
        session_id: String,
        proposal_id: String,
        accept: bool,
    },
    Detach {
        session_id: String,
        skill_name: String,
    },
    RecordFeedback(PendingFeedbackConfirmation),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingFeedbackConfirmation {
    pub workspace_id: String,
    pub stable_skill_name: String,
    pub lifecycle_version_id: Option<String>,
    pub choice: crate::client::ExplicitSkillFeedbackChoice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SkillsPane {
    List,
    Detail,
}

#[derive(Debug)]
pub struct SkillsTab {
    catalog: Option<crate::client::SkillCatalogProjectionSnapshot>,
    selected_name: Option<String>,
    recommendation_plan: Option<crate::client::SkillDailyPlanSnapshot>,
    focus_plan: Option<(String, crate::client::SkillDailyPlanSnapshot)>,
    session_id: Option<String>,
    session_skill_state: Option<crate::client::SessionSkillStateSnapshot>,
    session_skill_preview: Option<crate::client::SkillPreviewSnapshot>,
    active_skill_names: Vec<String>,
    recent_prompt: Option<String>,
    pending_use_confirmation: Option<String>,
    pending_feedback_confirmation: Option<PendingFeedbackConfirmation>,
    pending_intent: Option<SkillsIntent>,
    catalog_loaded: bool,
    catalog_error: Option<String>,
    plan_error: Option<String>,
    feedback_error: Option<String>,
    stale: bool,
    pane: SkillsPane,
}

impl Default for SkillsTab {
    fn default() -> Self {
        Self::new()
    }
}

impl SkillsTab {
    pub fn new() -> Self {
        Self {
            catalog: None,
            selected_name: None,
            recommendation_plan: None,
            focus_plan: None,
            session_id: None,
            session_skill_state: None,
            session_skill_preview: None,
            active_skill_names: Vec::new(),
            recent_prompt: None,
            pending_use_confirmation: None,
            pending_feedback_confirmation: None,
            pending_intent: None,
            catalog_loaded: false,
            catalog_error: None,
            plan_error: None,
            feedback_error: None,
            stale: false,
            pane: SkillsPane::List,
        }
    }

    pub fn sync_chat_context(
        &mut self,
        session_id: Option<String>,
        active_skill_names: Vec<String>,
        recent_prompt: Option<String>,
    ) {
        if self.session_id != session_id {
            self.pending_use_confirmation = None;
            self.pending_feedback_confirmation = None;
            self.session_skill_state = None;
            self.session_skill_preview = None;
        }
        self.session_id = session_id;
        self.active_skill_names =
            crate::client::ActiveSkillSet::from_names(active_skill_names).to_vec();
        self.recent_prompt = recent_prompt;
    }

    pub fn session_skill_state_request(&self) -> Option<String> {
        (self.session_skill_state.is_none())
            .then(|| self.session_id.clone())
            .flatten()
    }

    pub fn apply_session_skill_state(&mut self, state: crate::client::SessionSkillStateSnapshot) {
        if self.session_id.as_deref() != Some(state.session_id.as_str()) {
            return;
        }
        self.active_skill_names = state
            .active
            .iter()
            .map(|attachment| attachment.stable_skill_name.clone())
            .collect();
        self.session_skill_state = Some(state);
    }

    pub fn apply_session_skill_preview(&mut self, preview: crate::client::SkillPreviewSnapshot) {
        self.session_skill_preview = Some(preview);
    }

    pub fn set_catalog(&mut self, catalog: crate::client::SkillCatalogProjectionSnapshot) {
        let retained = self.selected_name.as_deref().and_then(|selected| {
            catalog
                .entries
                .iter()
                .find(|entry| entry.identity.stable_name == selected)
                .map(|entry| entry.identity.stable_name.clone())
        });
        self.selected_name = retained.or_else(|| {
            catalog
                .entries
                .first()
                .map(|entry| entry.identity.stable_name.clone())
        });
        self.catalog = Some(catalog);
        self.catalog_loaded = true;
        self.catalog_error = None;
        self.stale = false;
        self.pending_use_confirmation = None;
        self.pending_feedback_confirmation = None;
        self.queue_focus_preview();
    }

    pub fn set_catalog_error(&mut self, message: String) {
        self.catalog_error = Some(redact_dashboard_metadata(&message));
        self.catalog_loaded = true;
        self.stale = self.catalog.is_some();
    }

    pub fn set_recommendation_plan(&mut self, plan: crate::client::SkillDailyPlanSnapshot) {
        self.recommendation_plan = Some(plan);
        self.plan_error = None;
    }

    pub fn set_focus_plan(
        &mut self,
        skill_name: String,
        plan: crate::client::SkillDailyPlanSnapshot,
    ) {
        if self.selected_name.as_deref() == Some(skill_name.as_str()) {
            self.focus_plan = Some((skill_name, plan));
            self.pane = SkillsPane::Detail;
            self.plan_error = None;
            self.queue_recommendation_preview();
        }
    }

    pub fn set_plan_error(&mut self, skill_name: Option<String>, message: String) {
        if skill_name.as_deref().is_none() || skill_name.as_deref() == self.selected_name.as_deref()
        {
            self.plan_error = Some(redact_dashboard_metadata(&message));
        }
    }

    pub fn set_feedback_result(
        &mut self,
        skill_name: String,
        snapshot: crate::client::RecordExplicitSkillFeedbackSnapshot,
    ) {
        if let Some(entry) = self.catalog.as_mut().and_then(|catalog| {
            catalog
                .entries
                .iter_mut()
                .find(|entry| entry.identity.stable_name == skill_name)
        }) {
            entry.effectiveness.feedback = Some(snapshot.stable_snapshot);
        }
        self.feedback_error = None;
        self.pending_intent = Some(SkillsIntent::RefreshCatalog { refresh: true });
    }

    pub fn set_feedback_error(&mut self, message: String) {
        self.feedback_error = Some(redact_dashboard_metadata(&message));
    }

    pub fn take_pending_intent(&mut self) -> Option<SkillsIntent> {
        self.pending_intent.take()
    }

    pub fn can_use_skill(&self, skill_name: &str) -> bool {
        self.session_id.is_some()
            && !self
                .active_skill_names
                .iter()
                .any(|name| name == skill_name)
            && self.focus_plan.as_ref().is_some_and(|(requested, plan)| {
                requested == skill_name
                    && plan
                        .items
                        .iter()
                        .any(|item| item.stable_name == skill_name && item.is_directly_usable)
            })
    }

    pub fn pending_confirmation(&self) -> Option<&str> {
        self.pending_use_confirmation.as_deref()
    }
    pub fn selected_skill_name(&self) -> Option<&str> {
        self.selected_name.as_deref()
    }

    #[doc(hidden)]
    pub fn select_skill_for_test(&mut self, skill_name: &str) {
        if self.catalog.as_ref().is_some_and(|catalog| {
            catalog
                .entries
                .iter()
                .any(|entry| entry.identity.stable_name == skill_name)
        }) {
            self.selected_name = Some(skill_name.to_owned());
            self.pending_use_confirmation = None;
            self.pending_feedback_confirmation = None;
        }
    }

    fn selected_entry(&self) -> Option<&crate::client::SkillCatalogEntrySnapshot> {
        let selected = self.selected_name.as_deref()?;
        self.catalog
            .as_ref()?
            .entries
            .iter()
            .find(|entry| entry.identity.stable_name == selected)
    }

    fn focus_item(&self) -> Option<&crate::client::SkillDailyActionItemSnapshot> {
        let selected = self.selected_name.as_deref()?;
        let (name, plan) = self.focus_plan.as_ref()?;
        (name == selected)
            .then(|| plan.items.iter().find(|item| item.stable_name == selected))
            .flatten()
    }

    fn recommendation_item(
        &self,
        name: &str,
    ) -> Option<&crate::client::SkillDailyActionItemSnapshot> {
        self.recommendation_plan
            .as_ref()?
            .items
            .iter()
            .find(|item| item.stable_name == name)
    }

    fn select_offset(&mut self, offset: isize) {
        let Some(catalog) = self.catalog.as_ref() else {
            return;
        };
        if catalog.entries.is_empty() {
            return;
        }
        let current = self
            .selected_name
            .as_deref()
            .and_then(|name| {
                catalog
                    .entries
                    .iter()
                    .position(|entry| entry.identity.stable_name == name)
            })
            .unwrap_or(0);
        let next =
            (current as isize + offset).clamp(0, catalog.entries.len() as isize - 1) as usize;
        self.selected_name = Some(catalog.entries[next].identity.stable_name.clone());
        self.pending_use_confirmation = None;
        self.pending_feedback_confirmation = None;
        self.focus_plan = None;
        self.queue_focus_preview();
    }

    fn queue_recommendation_preview(&mut self) {
        let (Some(catalog), Some(prompt_preview)) =
            (self.catalog.as_ref(), self.recent_prompt.clone())
        else {
            return;
        };
        self.pending_intent = Some(SkillsIntent::PreviewRecommendation {
            workspace_id: catalog.scope.workspace_id.clone(),
            prompt_preview,
            active_skill_names: self.active_skill_names.clone(),
        });
    }
    fn queue_focus_preview(&mut self) {
        let (Some(catalog), Some(skill_name)) = (self.catalog.as_ref(), self.selected_name.clone())
        else {
            return;
        };
        self.pending_intent = Some(SkillsIntent::PreviewFocus {
            workspace_id: catalog.scope.workspace_id.clone(),
            skill_name,
            active_skill_names: self.active_skill_names.clone(),
        });
    }

    fn arm_feedback(&mut self, choice: crate::client::ExplicitSkillFeedbackChoice) -> TabAction {
        let (Some(catalog), Some(entry)) = (self.catalog.as_ref(), self.selected_entry()) else {
            return TabAction::Status("Skills feedback unavailable".to_owned());
        };
        let lifecycle_version_id = entry
            .effectiveness
            .feedback
            .as_ref()
            .and_then(|feedback| feedback.lifecycle_version_id.clone());
        let stable_skill_name = entry.identity.stable_name.clone();
        self.pending_use_confirmation = None;
        self.pending_feedback_confirmation = Some(PendingFeedbackConfirmation {
            workspace_id: catalog.scope.workspace_id.clone(),
            stable_skill_name: stable_skill_name.clone(),
            lifecycle_version_id,
            choice,
        });
        TabAction::Status(format!(
            "confirm {} feedback for {stable_skill_name}",
            feedback_choice_label(choice)
        ))
    }

    fn projected_lines(&self) -> Vec<String> {
        let mut lines = vec![
            "Active: Skills".to_owned(),
            "keys: Up/Down select | Enter detail/confirm | Esc list/cancel | r refresh | u use | h/x/n feedback".to_owned(),
        ];
        if let Some(error) = &self.catalog_error {
            lines.push(format!(
                "catalog error{}: {error}",
                if self.stale {
                    " (stale data retained)"
                } else {
                    ""
                }
            ));
        }
        let Some(catalog) = self.catalog.as_ref() else {
            lines.push(
                if self.catalog_loaded {
                    "no skills reported by service"
                } else {
                    "Loading skill catalog..."
                }
                .to_owned(),
            );
            return lines;
        };
        if catalog.entries.is_empty() {
            lines.push("no skills reported by service".to_owned());
            return lines;
        }
        let daily = self
            .focus_plan
            .as_ref()
            .map(|(_, plan)| plan)
            .or(self.recommendation_plan.as_ref());
        let mut projection =
            zen_agent_presentation::ProjectionSession::new("legacy:operator:skills");
        let document = zen_agent_presentation::project_operator_skills(
            catalog,
            self.session_skill_state.as_ref(),
            daily,
            self.session_skill_preview.as_ref(),
            &mut projection,
        );
        for block in document.blocks.into_iter().skip(1) {
            let zen_agent_presentation::PresentationBlock::Status(block) = block else {
                continue;
            };
            let Some(entry) = catalog
                .entries
                .iter()
                .find(|entry| entry.identity.stable_name == block.summary)
            else {
                continue;
            };
            let name = &entry.identity.stable_name;
            let marker = if self.selected_name.as_deref() == Some(name) {
                ">"
            } else {
                " "
            };
            let active = if self.active_skill_names.iter().any(|item| item == name) {
                " (active)"
            } else {
                ""
            };
            let recommendation = self
                .recommendation_item(name)
                .map(|item| {
                    let posture = item
                        .recommendation_posture
                        .as_ref()
                        .map(|value| value.as_str())
                        .unwrap_or("unavailable");
                    let posture = posture.rsplit('.').next().unwrap_or(posture);
                    item.recommendation_score
                        .map(|score| format!(" | {posture} score={score}"))
                        .unwrap_or_else(|| format!(" | {posture}"))
                })
                .unwrap_or_default();
            lines.push(format!(
                "{marker} {name}{active} | {}{recommendation}",
                block.state
            ));
        }
        if self.pane == SkillsPane::Detail {
            self.push_detail(&mut lines);
        }
        lines
    }

    fn push_detail(&self, lines: &mut Vec<String>) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        lines.push("Skill Detail".to_owned());
        lines.push(format!("name: {}", entry.identity.stable_name));
        lines.push(format!("availability: {}", entry.availability.as_str()));
        lines.push(format!(
            "diagnostics: {} issues={}",
            entry.diagnostics.posture, entry.diagnostics.issue_count
        ));
        lines.push(format!("readiness: {}", entry.readiness.posture));
        lines.push(format!(
            "effectiveness: {} success={}/{}",
            entry.effectiveness.posture,
            entry.effectiveness.success_count,
            entry.effectiveness.usage_count
        ));
        if let Some(feedback) = &entry.effectiveness.feedback {
            lines.push(format!("sample_count: {}", feedback.sample_count));
            lines.push(format!(
                "funnel: recommended={} selected={} attached={}",
                feedback.recommended_count, feedback.selected_count, feedback.attached_count
            ));
            lines.push(format!(
                "outcomes: succeeded={} failed={}",
                feedback.succeeded_outcome_count, feedback.failed_outcome_count
            ));
            lines.push(format!(
                "operator_feedback: helpful={} unhelpful={} needs_review={}",
                feedback.helpful_count, feedback.unhelpful_count, feedback.needs_review_count
            ));
            lines.push(format!("feedback_posture: {}", feedback.posture));
            for reason in &feedback.skipped_reason_histogram {
                lines.push(format!(
                    "skip_reason: {} count={}",
                    reason.reason_code, reason.count
                ));
            }
            lines.push(format!(
                "feedback_reasons: {}",
                feedback.reason_codes.join(",")
            ));
            lines.push(format!("feedback_next_action: {}", feedback.next_action));
        }
        lines.push(format!(
            "reasons: {}",
            entry
                .reason_codes
                .iter()
                .map(|reason| reason.as_str())
                .collect::<Vec<_>>()
                .join(",")
        ));
        lines.push(format!("next action: {}", entry.next_action.as_str()));
        lines.push(format!(
            "summary: {}",
            redact_dashboard_metadata(&entry.human_summary)
        ));
        if let Some(item) = self.focus_item() {
            lines.push(format!(
                "plan: {}",
                redact_dashboard_metadata(&item.human_summary)
            ));
            if let Some(command) = &item.command_hint {
                lines.push(format!(
                    "command hint: {} [display only]",
                    redact_dashboard_metadata(command)
                ));
            }
        } else {
            lines.push("daily plan detail unavailable".to_owned());
        }
        if let Some(error) = &self.plan_error {
            lines.push(format!("daily plan error: {error}"));
        }
        if let Some(error) = &self.feedback_error {
            lines.push(format!("feedback error: {error}"));
        }
        if let Some(skill_name) = &self.pending_use_confirmation {
            lines.push(format!(
                "confirm: press u again to add {skill_name} to current Chat only"
            ));
        }
        if let Some(feedback) = &self.pending_feedback_confirmation {
            lines.push(format!(
                "confirm feedback: {} for {} | Enter confirm | Esc cancel",
                feedback_choice_label(feedback.choice),
                feedback.stable_skill_name
            ));
        }
        if self.session_id.is_none() {
            lines.push("use disabled: create or select a Chat session".to_owned());
        }
        if let Some(state) = &self.session_skill_state {
            lines.push(format!("session skill revision: {}", state.revision));
        }
        if let Some(preview) = &self.session_skill_preview {
            lines.push(format!(
                "preview: {} posture={} next_action={}",
                preview.content_identity.stable_skill_name,
                preview.posture.as_str(),
                preview.next_action.as_str()
            ));
            if let Some(proposal) = &preview.proposal {
                lines.push(format!(
                    "proposal: {} status={} | a accept | x reject",
                    proposal.proposal_id,
                    proposal.status.as_str()
                ));
            }
        }
    }
}

impl DashboardTabPanel for SkillsTab {
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn tab(&self) -> DashboardTab {
        DashboardTab::Skills
    }
    fn draw_lines(&self, _state: &DashboardState) -> Vec<String> {
        self.projected_lines()
    }

    fn handle_key(&mut self, key: KeyEvent) -> TabAction {
        if key.kind != KeyEventKind::Press {
            return TabAction::None;
        }
        match key.code {
            KeyCode::Char('p') => {
                let (Some(session_id), Some(skill_name)) =
                    (self.session_id.clone(), self.selected_name.clone())
                else {
                    return TabAction::Status("Chat session and skill required".to_owned());
                };
                self.pending_intent = Some(SkillsIntent::Preview {
                    session_id,
                    skill_name,
                });
                TabAction::Status("Skill preview requested".to_owned())
            }
            KeyCode::Char('a') | KeyCode::Char('x')
                if self
                    .session_skill_preview
                    .as_ref()
                    .and_then(|preview| preview.proposal.as_ref())
                    .is_some() =>
            {
                let Some(session_id) = self.session_id.clone() else {
                    return TabAction::Status("Chat session required".to_owned());
                };
                let Some(proposal_id) = self
                    .session_skill_preview
                    .as_ref()
                    .and_then(|preview| preview.proposal.as_ref())
                    .map(|proposal| proposal.proposal_id.clone())
                else {
                    return TabAction::Status("No pending skill proposal".to_owned());
                };
                self.pending_intent = Some(SkillsIntent::ResolveProposal {
                    session_id,
                    proposal_id,
                    accept: key.code == KeyCode::Char('a'),
                });
                TabAction::Status("Skill proposal decision requested".to_owned())
            }
            KeyCode::Char('d') => {
                let (Some(session_id), Some(skill_name)) =
                    (self.session_id.clone(), self.selected_name.clone())
                else {
                    return TabAction::Status("Chat session and skill required".to_owned());
                };
                self.pending_intent = Some(SkillsIntent::Detach {
                    session_id,
                    skill_name,
                });
                TabAction::Status("Session skill detach requested".to_owned())
            }
            KeyCode::Char('u') => {
                let Some(skill_name) = self.selected_name.clone() else {
                    return TabAction::None;
                };
                if !self.can_use_skill(&skill_name) {
                    return TabAction::Status("Skill use disabled".to_owned());
                }
                self.pending_feedback_confirmation = None;
                if self.pending_use_confirmation.as_deref() == Some(skill_name.as_str()) {
                    self.pending_use_confirmation = None;
                    let Some(session_id) = self.session_id.clone() else {
                        return TabAction::Status("Chat session required".to_owned());
                    };
                    self.pending_intent = Some(SkillsIntent::AttachDirect {
                        session_id,
                        skill_name,
                    });
                    TabAction::Status("Skills use confirmed".to_owned())
                } else {
                    self.pending_use_confirmation = Some(skill_name.clone());
                    TabAction::Status(format!("press u again to add {skill_name} to current Chat"))
                }
            }
            KeyCode::Char('r') => {
                self.pending_feedback_confirmation = None;
                self.pending_intent = Some(SkillsIntent::RefreshCatalog { refresh: true });
                TabAction::Status("Skills refresh requested".to_owned())
            }
            KeyCode::Down => {
                self.select_offset(1);
                TabAction::Status("Skills selection changed".to_owned())
            }
            KeyCode::Up => {
                self.select_offset(-1);
                TabAction::Status("Skills selection changed".to_owned())
            }
            KeyCode::Char('h') if self.pane == SkillsPane::Detail => {
                self.arm_feedback(crate::client::ExplicitSkillFeedbackChoice::Helpful)
            }
            KeyCode::Char('x') if self.pane == SkillsPane::Detail => {
                self.arm_feedback(crate::client::ExplicitSkillFeedbackChoice::Unhelpful)
            }
            KeyCode::Char('n') if self.pane == SkillsPane::Detail => {
                self.arm_feedback(crate::client::ExplicitSkillFeedbackChoice::NeedsReview)
            }
            KeyCode::Enter if self.pending_feedback_confirmation.is_some() => {
                let feedback = self
                    .pending_feedback_confirmation
                    .take()
                    .expect("pending feedback confirmation");
                self.pending_intent = Some(SkillsIntent::RecordFeedback(feedback));
                TabAction::Status("Skills feedback confirmed".to_owned())
            }
            KeyCode::Enter if self.selected_name.is_some() => {
                self.pane = SkillsPane::Detail;
                self.queue_focus_preview();
                TabAction::Status("Skills detail opened".to_owned())
            }
            KeyCode::Esc if self.pending_feedback_confirmation.take().is_some() => {
                TabAction::Status("Skills feedback canceled".to_owned())
            }
            KeyCode::Esc if self.pending_use_confirmation.take().is_some() => {
                TabAction::Status("Skills use canceled".to_owned())
            }
            KeyCode::Esc if self.pane == SkillsPane::Detail => {
                self.pane = SkillsPane::List;
                TabAction::Status("Skills list opened".to_owned())
            }
            _ => TabAction::None,
        }
    }

    fn on_focus(&mut self) {
        if !self.catalog_loaded {
            self.pending_intent = Some(SkillsIntent::RefreshCatalog { refresh: false });
        }
    }
}

fn feedback_choice_label(choice: crate::client::ExplicitSkillFeedbackChoice) -> &'static str {
    match choice {
        crate::client::ExplicitSkillFeedbackChoice::Helpful => "helpful",
        crate::client::ExplicitSkillFeedbackChoice::Unhelpful => "unhelpful",
        crate::client::ExplicitSkillFeedbackChoice::NeedsReview => "needs-review",
    }
}
