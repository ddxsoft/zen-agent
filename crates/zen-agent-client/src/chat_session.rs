use crate::error::ClientError;
use crate::snapshots::SubmitPromptSnapshot;

const SKILL_STATUS_MAX_NAMES_CHARS: usize = 80;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActiveSkillSet {
    names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillDirectiveAction {
    Add,
    Remove,
    List,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillDirective {
    pub action: SkillDirectiveAction,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillDirectiveOutcome {
    pub changed: bool,
    pub active_skills: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSubmitPromptCommand {
    pub session_id: String,
    pub prompt_text: String,
    pub skill_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSessionDriver {
    endpoint: String,
    session_id: String,
    active_skills: ActiveSkillSet,
}

impl ActiveSkillSet {
    pub fn from_names<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut set = Self::default();
        for name in names {
            set.add(name);
        }
        set
    }

    pub fn as_slice(&self) -> &[String] {
        &self.names
    }

    pub fn to_vec(&self) -> Vec<String> {
        self.names.clone()
    }

    pub fn add(&mut self, name: impl Into<String>) -> bool {
        let normalized = normalize_skill_name(name);
        if normalized.is_empty() || self.names.iter().any(|item| item == &normalized) {
            return false;
        }
        self.names.push(normalized);
        true
    }

    pub fn remove(&mut self, name: &str) -> bool {
        let normalized = normalize_skill_name(name);
        let before = self.names.len();
        self.names.retain(|item| item != &normalized);
        self.names.len() != before
    }

    pub fn apply_directive(&mut self, directive: SkillDirective) -> SkillDirectiveOutcome {
        let changed = match (&directive.action, directive.name.as_deref()) {
            (SkillDirectiveAction::Add, Some(name)) => self.add(name),
            (SkillDirectiveAction::Remove, Some(name)) => self.remove(name),
            (SkillDirectiveAction::List, _) => false,
            (_, None) => false,
        };
        let active_skills = self.to_vec();
        SkillDirectiveOutcome {
            changed,
            message: format_skill_status(&active_skills),
            active_skills,
        }
    }
}

pub fn parse_skill_directive(input: &str) -> Option<SkillDirective> {
    let trimmed = input.trim();
    if trimmed == "/skill" {
        return Some(SkillDirective {
            action: SkillDirectiveAction::List,
            name: None,
        });
    }
    let rest = trimmed.strip_prefix("/skill ")?;
    let name = normalize_skill_name(rest);
    if name.is_empty() {
        return Some(SkillDirective {
            action: SkillDirectiveAction::List,
            name: None,
        });
    }
    if let Some(remove) = name.strip_prefix('-') {
        let remove = normalize_skill_name(remove);
        return Some(SkillDirective {
            action: SkillDirectiveAction::Remove,
            name: (!remove.is_empty()).then_some(remove),
        });
    }
    Some(SkillDirective {
        action: SkillDirectiveAction::Add,
        name: Some(name),
    })
}

pub fn format_skill_status(active_skills: &[String]) -> String {
    if active_skills.is_empty() {
        return "skills: none".to_owned();
    }
    let joined = active_skills.join(",");
    if joined.chars().count() <= SKILL_STATUS_MAX_NAMES_CHARS {
        format!("skills: {joined}")
    } else {
        let truncated: String = joined.chars().take(SKILL_STATUS_MAX_NAMES_CHARS).collect();
        format!("skills: {truncated}...")
    }
}

fn normalize_skill_name(name: impl Into<String>) -> String {
    name.into().trim().to_owned()
}

impl ChatSessionDriver {
    pub fn new(endpoint: impl Into<String>, session_id: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            session_id: session_id.into(),
            active_skills: ActiveSkillSet::default(),
        }
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn active_skills(&self) -> &[String] {
        self.active_skills.as_slice()
    }

    pub fn set_active_skills<I, S>(&mut self, names: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.active_skills = ActiveSkillSet::from_names(names);
    }

    pub fn with_active_skills<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.set_active_skills(names);
        self
    }

    pub fn apply_skill_directive(&mut self, directive: SkillDirective) -> SkillDirectiveOutcome {
        self.active_skills.apply_directive(directive)
    }

    pub fn submit_command(&self, prompt_text: impl Into<String>) -> ChatSubmitPromptCommand {
        ChatSubmitPromptCommand {
            session_id: self.session_id.clone(),
            prompt_text: prompt_text.into(),
            skill_names: self.active_skills.to_vec(),
        }
    }

    pub async fn submit_prompt(
        &self,
        prompt_text: impl Into<String>,
    ) -> Result<SubmitPromptSnapshot, ClientError> {
        let command = self.submit_command(prompt_text);
        crate::session::submit_prompt_with_skills(
            self.endpoint.clone(),
            command.session_id,
            command.prompt_text,
            command.skill_names,
        )
        .await
    }
}
