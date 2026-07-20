use std::collections::{HashMap, HashSet};

use crate::{
    error::{BridgeError, BridgeErrorKind},
    map::{
        events::ToolProjectionEvent,
        tool_calls::APPROVAL_DENIED_SUMMARY,
        tool_calls::{ToolFailureReason, ToolProjectionStatus, ToolTerminalProjection},
    },
};

pub const MAX_TOOL_CALLS_PER_TURN: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectionAction {
    EmitInitial {
        tool_call_id: String,
        title: String,
    },
    EmitStatus {
        tool_call_id: String,
        status: ToolProjectionStatus,
        failure_reason: Option<ToolFailureReason>,
        output_summary: Option<String>,
    },
    IgnoreDuplicate,
}

pub struct ToolProjectionLedger {
    turn_id: String,
    entries: HashMap<String, ToolProjectionEntry>,
    nonblocking_approval_gates: HashSet<String>,
}

#[derive(Clone)]
struct ToolProjectionEntry {
    title: String,
    state: ToolProjectionState,
    _last_sequence: u64,
}

#[derive(Clone, PartialEq, Eq)]
enum ToolProjectionState {
    Pending,
    InProgress,
    Terminal(ToolTerminalProjection),
}

enum ObservedKind {
    Requested,
    Started,
    Completed(ToolTerminalProjection),
}

struct ObservedEvent {
    sequence: u64,
    turn_id: String,
    tool_call_id: String,
    title: String,
    kind: ObservedKind,
}

impl ToolProjectionLedger {
    pub fn new(turn_id: impl Into<String>) -> Self {
        Self {
            turn_id: turn_id.into(),
            entries: HashMap::new(),
            nonblocking_approval_gates: HashSet::new(),
        }
    }

    pub fn observe(
        &mut self,
        event: ToolProjectionEvent,
    ) -> Result<Vec<ProjectionAction>, BridgeError> {
        let event = ObservedEvent::from(event);
        if event.turn_id != self.turn_id {
            return Err(invalid_transition());
        }
        validate_completed_kind(&event.kind)?;
        self.nonblocking_approval_gates.remove(&event.tool_call_id);

        if let Some(existing) = self.entries.get(&event.tool_call_id).cloned() {
            if existing.title != event.title {
                return Err(invalid_transition());
            }
            let (next_state, actions) =
                transition_existing(&event.tool_call_id, &existing.state, &event.kind)?;
            let entry = self
                .entries
                .get_mut(&event.tool_call_id)
                .expect("entry checked above");
            entry.state = next_state;
            entry._last_sequence = event.sequence;
            return Ok(actions);
        }

        if self.entries.len() >= MAX_TOOL_CALLS_PER_TURN {
            return Err(limit_exceeded());
        }

        let (state, actions) = match event.kind {
            ObservedKind::Requested => (
                ToolProjectionState::Pending,
                vec![ProjectionAction::EmitInitial {
                    tool_call_id: event.tool_call_id.clone(),
                    title: event.title.clone(),
                }],
            ),
            ObservedKind::Started => (
                ToolProjectionState::InProgress,
                vec![
                    ProjectionAction::EmitInitial {
                        tool_call_id: event.tool_call_id.clone(),
                        title: event.title.clone(),
                    },
                    status_action(
                        &event.tool_call_id,
                        ToolProjectionStatus::InProgress,
                        None,
                        None,
                    ),
                ],
            ),
            ObservedKind::Completed(terminal) => {
                let terminal_action = terminal_action(&event.tool_call_id, &terminal);
                (
                    ToolProjectionState::Terminal(terminal),
                    vec![
                        ProjectionAction::EmitInitial {
                            tool_call_id: event.tool_call_id.clone(),
                            title: event.title.clone(),
                        },
                        terminal_action,
                    ],
                )
            }
        };
        self.entries.insert(
            event.tool_call_id,
            ToolProjectionEntry {
                title: event.title,
                state,
                _last_sequence: event.sequence,
            },
        );
        Ok(actions)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, tool_call_id: &str) -> bool {
        self.entries.contains_key(tool_call_id)
    }

    pub fn is_denied_terminal(&self, tool_call_id: &str) -> bool {
        matches!(
            self.entries.get(tool_call_id).map(|entry| &entry.state),
            Some(ToolProjectionState::Terminal(terminal))
                if terminal.status == ToolProjectionStatus::Failed
                    && terminal.failure_reason == Some(ToolFailureReason::Denied)
        )
    }

    pub fn terminalize_denied(
        &mut self,
        sequence: u64,
        tool_call_id: &str,
    ) -> Result<Vec<ProjectionAction>, BridgeError> {
        let existing = self
            .entries
            .get(tool_call_id)
            .cloned()
            .ok_or_else(invalid_transition)?;
        let terminal = ToolTerminalProjection {
            status: ToolProjectionStatus::Failed,
            failure_reason: Some(ToolFailureReason::Denied),
            output_summary: APPROVAL_DENIED_SUMMARY.to_owned(),
            diagnostic_reason: None,
        };
        let (next_state, actions) = transition_existing(
            tool_call_id,
            &existing.state,
            &ObservedKind::Completed(terminal),
        )?;
        let entry = self
            .entries
            .get_mut(tool_call_id)
            .expect("entry checked above");
        entry.state = next_state;
        entry._last_sequence = sequence;
        Ok(actions)
    }

    pub fn terminalize_cancelled(&mut self, sequence: u64) -> Vec<ProjectionAction> {
        let mut ids = self.entries.keys().cloned().collect::<Vec<_>>();
        ids.sort();
        let mut actions = Vec::new();
        for id in ids {
            let entry = self
                .entries
                .get_mut(&id)
                .expect("key collected from ledger");
            if matches!(entry.state, ToolProjectionState::Terminal(_)) {
                continue;
            }
            let terminal = ToolTerminalProjection {
                status: ToolProjectionStatus::Failed,
                failure_reason: Some(ToolFailureReason::Cancelled),
                output_summary: "Tool call cancelled".to_owned(),
                diagnostic_reason: None,
            };
            entry.state = ToolProjectionState::Terminal(terminal.clone());
            entry._last_sequence = sequence;
            actions.push(terminal_action(&id, &terminal));
        }
        actions
    }

    pub fn mark_approved_gate_nonblocking(&mut self, tool_call_id: &str) {
        if self.entries.contains_key(tool_call_id) {
            self.nonblocking_approval_gates
                .insert(tool_call_id.to_owned());
        }
    }

    pub fn all_terminal(&self) -> bool {
        self.entries.iter().all(|(tool_call_id, entry)| {
            self.nonblocking_approval_gates.contains(tool_call_id)
                || matches!(entry.state, ToolProjectionState::Terminal(_))
        })
    }
}

impl From<ToolProjectionEvent> for ObservedEvent {
    fn from(event: ToolProjectionEvent) -> Self {
        match event {
            ToolProjectionEvent::Requested {
                sequence,
                turn_id,
                tool_call_id,
                title,
            } => Self {
                sequence,
                turn_id,
                tool_call_id,
                title,
                kind: ObservedKind::Requested,
            },
            ToolProjectionEvent::Started {
                sequence,
                turn_id,
                tool_call_id,
                title,
            } => Self {
                sequence,
                turn_id,
                tool_call_id,
                title,
                kind: ObservedKind::Started,
            },
            ToolProjectionEvent::Completed {
                sequence,
                turn_id,
                tool_call_id,
                title,
                terminal,
            } => Self {
                sequence,
                turn_id,
                tool_call_id,
                title,
                kind: ObservedKind::Completed(terminal),
            },
        }
    }
}

fn transition_existing(
    tool_call_id: &str,
    state: &ToolProjectionState,
    kind: &ObservedKind,
) -> Result<(ToolProjectionState, Vec<ProjectionAction>), BridgeError> {
    match (state, kind) {
        (ToolProjectionState::Pending, ObservedKind::Requested)
        | (ToolProjectionState::InProgress, ObservedKind::Started) => {
            Ok((state.clone(), vec![ProjectionAction::IgnoreDuplicate]))
        }
        (ToolProjectionState::Pending, ObservedKind::Started) => Ok((
            ToolProjectionState::InProgress,
            vec![status_action(
                tool_call_id,
                ToolProjectionStatus::InProgress,
                None,
                None,
            )],
        )),
        (
            ToolProjectionState::Pending | ToolProjectionState::InProgress,
            ObservedKind::Completed(terminal),
        ) => Ok((
            ToolProjectionState::Terminal(terminal.clone()),
            vec![terminal_action(tool_call_id, terminal)],
        )),
        (ToolProjectionState::Terminal(existing), ObservedKind::Completed(terminal))
            if existing == terminal =>
        {
            Ok((state.clone(), vec![ProjectionAction::IgnoreDuplicate]))
        }
        _ => Err(invalid_transition()),
    }
}

fn validate_completed_kind(kind: &ObservedKind) -> Result<(), BridgeError> {
    if let ObservedKind::Completed(terminal) = kind {
        if !matches!(
            terminal.status,
            ToolProjectionStatus::Completed | ToolProjectionStatus::Failed
        ) {
            return Err(invalid_transition());
        }
    }
    Ok(())
}

fn terminal_action(tool_call_id: &str, terminal: &ToolTerminalProjection) -> ProjectionAction {
    status_action(
        tool_call_id,
        terminal.status,
        terminal.failure_reason,
        Some(terminal.output_summary.clone()),
    )
}

fn status_action(
    tool_call_id: &str,
    status: ToolProjectionStatus,
    failure_reason: Option<ToolFailureReason>,
    output_summary: Option<String>,
) -> ProjectionAction {
    ProjectionAction::EmitStatus {
        tool_call_id: tool_call_id.to_owned(),
        status,
        failure_reason,
        output_summary,
    }
}

fn invalid_transition() -> BridgeError {
    BridgeError::new(
        BridgeErrorKind::Internal,
        "acp.tool_projection.invalid_transition",
    )
}

fn limit_exceeded() -> BridgeError {
    BridgeError::new(
        BridgeErrorKind::Internal,
        "acp.tool_projection.limit_exceeded",
    )
}
