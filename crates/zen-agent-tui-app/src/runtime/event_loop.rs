use tokio::sync::mpsc::error::TryRecvError;

use crate::app::{
    reduce, Action, AppState, DirtyRegions, ServiceAction, TerminalAction, WatchMode,
};
use crate::effect::{Effect, EffectCompletion, EffectId, EffectKind, EffectResult};

use super::{
    RuntimeInput, RuntimeQueues, ScopedServiceBatch, SequenceOutcome, SequenceProcessor, TimerEvent,
};

pub const SERVICE_EVENTS_PER_CYCLE: usize = 64;

pub trait EffectDispatcher {
    fn dispatch(&mut self, effect: Effect);
}

pub trait RuntimeRenderer {
    type Error;

    fn draw(&mut self, state: &AppState) -> Result<(), Self::Error>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CycleControl {
    Continue,
    Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CycleReport {
    pub control: CycleControl,
    pub terminal_checks: u64,
    pub completion_checks: u64,
    pub service_events: usize,
    pub completions: u64,
    pub timer_events: u64,
    pub effects_dispatched: u64,
    pub draws: u64,
    pub stale_service_batches: u64,
    pub stale_completions: u64,
}

impl Default for CycleReport {
    fn default() -> Self {
        Self {
            control: CycleControl::Continue,
            terminal_checks: 0,
            completion_checks: 0,
            service_events: 0,
            completions: 0,
            timer_events: 0,
            effects_dispatched: 0,
            draws: 0,
            stale_service_batches: 0,
            stale_completions: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RuntimeStats {
    pub cycles: u64,
    pub terminal_checks: u64,
    pub completion_checks: u64,
    pub service_events: u64,
    pub completions: u64,
    pub timer_events: u64,
    pub effects_dispatched: u64,
    pub draws: u64,
    pub stale_service_batches: u64,
    pub stale_completions: u64,
}

pub struct RuntimeDriver<D, R> {
    state: AppState,
    sequence: SequenceProcessor,
    queues: RuntimeQueues,
    dispatcher: D,
    renderer: R,
    active_watch_id: Option<EffectId>,
    redraw_pending: bool,
    terminal_size: Option<(u16, u16)>,
    stats: RuntimeStats,
}

impl<D, R> RuntimeDriver<D, R>
where
    D: EffectDispatcher,
    R: RuntimeRenderer,
{
    pub fn new(state: AppState, queues: RuntimeQueues, dispatcher: D, renderer: R) -> Self {
        let sequence =
            SequenceProcessor::new(state.effect_scope(), state.conversation.applied_sequence);
        let redraw_pending = state.dirty != DirtyRegions::NONE;
        Self {
            state,
            sequence,
            queues,
            dispatcher,
            renderer,
            active_watch_id: None,
            redraw_pending,
            terminal_size: None,
            stats: RuntimeStats::default(),
        }
    }

    pub const fn state(&self) -> &AppState {
        &self.state
    }

    pub const fn terminal_size(&self) -> Option<(u16, u16)> {
        self.terminal_size
    }

    pub const fn stats(&self) -> RuntimeStats {
        self.stats
    }

    pub fn dispatch_action(&mut self, action: Action) -> CycleControl {
        let mut effects = Vec::new();
        let control = self.apply_action(action, &mut effects);
        for effect in effects {
            self.dispatcher.dispatch(effect);
            self.stats.effects_dispatched += 1;
        }
        control
    }

    pub async fn run_cycle(&mut self) -> Result<CycleReport, R::Error> {
        let mut report = CycleReport::default();
        let mut effects = Vec::new();
        let mut consumed_input = false;

        consumed_input |= self.try_terminal(&mut report, &mut effects);
        consumed_input |= self.try_completion(&mut report, &mut effects);

        for _ in 0..SERVICE_EVENTS_PER_CYCLE {
            match self.queues.service_rx.try_recv() {
                Ok(batch) => {
                    consumed_input = true;
                    report.service_events += 1;
                    self.apply_service(batch, &mut report, &mut effects);
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }

        consumed_input |= self.try_terminal(&mut report, &mut effects);
        consumed_input |= self.try_completion(&mut report, &mut effects);
        consumed_input |= self.try_timer(&mut report, &mut effects);

        if !consumed_input && !self.redraw_pending {
            self.await_one(&mut report, &mut effects).await;
        }

        for effect in effects {
            self.dispatcher.dispatch(effect);
            report.effects_dispatched += 1;
        }

        if self.redraw_pending {
            self.renderer.draw(&self.state)?;
            self.redraw_pending = false;
            self.state.dirty = DirtyRegions::NONE;
            report.draws = 1;
        }

        if report.control == CycleControl::Continue && self.all_sources_closed() {
            report.control = CycleControl::Exit;
        }
        self.record_report(report);
        Ok(report)
    }

    pub async fn run_until_exit(&mut self) -> Result<RuntimeStats, R::Error> {
        loop {
            if self.run_cycle().await?.control == CycleControl::Exit {
                return Ok(self.stats);
            }
        }
    }

    fn try_terminal(&mut self, report: &mut CycleReport, effects: &mut Vec<Effect>) -> bool {
        report.terminal_checks += 1;
        match self.queues.terminal_rx.try_recv() {
            Ok(input) => {
                report.control =
                    merge_control(report.control, self.apply_runtime_input(input, effects));
                true
            }
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => false,
        }
    }

    fn try_completion(&mut self, report: &mut CycleReport, effects: &mut Vec<Effect>) -> bool {
        report.completion_checks += 1;
        match self.queues.completion_rx.try_recv() {
            Ok(completion) => {
                report.completions += 1;
                self.apply_completion(completion, report, effects);
                true
            }
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => false,
        }
    }

    fn try_timer(&mut self, report: &mut CycleReport, effects: &mut Vec<Effect>) -> bool {
        if !matches!(self.queues.timer_rx.has_changed(), Ok(true)) {
            return false;
        }
        let event = *self.queues.timer_rx.borrow_and_update();
        let Some(TimerEvent::Tick(instant)) = event else {
            return false;
        };
        report.timer_events += 1;
        self.apply_action(Action::Tick(instant), effects);
        true
    }

    async fn await_one(&mut self, report: &mut CycleReport, effects: &mut Vec<Effect>) {
        // RuntimeInput intentionally owns the frozen Action contract.
        #[allow(clippy::large_enum_variant)]
        enum ReadyInput {
            Terminal(Option<RuntimeInput>),
            Service(Option<ScopedServiceBatch>),
            Completion(Option<EffectCompletion>),
            Timer(Result<(), tokio::sync::watch::error::RecvError>),
        }

        let ready = tokio::select! {
            terminal = self.queues.terminal_rx.recv() => ReadyInput::Terminal(terminal),
            service = self.queues.service_rx.recv() => ReadyInput::Service(service),
            completion = self.queues.completion_rx.recv() => ReadyInput::Completion(completion),
            timer = self.queues.timer_rx.changed() => ReadyInput::Timer(timer),
        };

        match ready {
            ReadyInput::Terminal(Some(input)) => {
                report.control =
                    merge_control(report.control, self.apply_runtime_input(input, effects));
            }
            ReadyInput::Service(Some(batch)) => {
                report.service_events += 1;
                self.apply_service(batch, report, effects);
            }
            ReadyInput::Completion(Some(completion)) => {
                report.completions += 1;
                self.apply_completion(completion, report, effects);
            }
            ReadyInput::Timer(Ok(())) => {
                let event = *self.queues.timer_rx.borrow_and_update();
                if let Some(TimerEvent::Tick(instant)) = event {
                    report.timer_events += 1;
                    self.apply_action(Action::Tick(instant), effects);
                }
            }
            ReadyInput::Terminal(None)
            | ReadyInput::Service(None)
            | ReadyInput::Completion(None)
            | ReadyInput::Timer(Err(_)) => {}
        }
    }

    fn apply_service(
        &mut self,
        batch: ScopedServiceBatch,
        report: &mut CycleReport,
        effects: &mut Vec<Effect>,
    ) {
        if self.active_watch_id != Some(batch.effect_id)
            || !self.state.effect_is_active(batch.effect_id, &batch.scope)
            || self.state.session.selected_session_id.as_deref() != Some(batch.session_id.as_str())
        {
            report.stale_service_batches += 1;
            return;
        }

        let effective_mode = batch.effective_mode;
        let degraded = batch.notice_code.is_some();
        let has_events = !batch.events.is_empty();
        let scope = batch.scope.clone();
        let outcome = self.sequence.push(batch);
        if matches!(outcome, SequenceOutcome::Stale) {
            report.stale_service_batches += 1;
            return;
        }

        if effective_mode == WatchMode::Poll && degraded {
            self.apply_action(
                Action::Service(ServiceAction::WatchModeChanged {
                    scope,
                    mode: WatchMode::Poll,
                }),
                effects,
            );
        }
        if effective_mode == self.state.session.requested_watch_mode
            && !degraded
            && has_events
            && matches!(outcome, SequenceOutcome::Applied(_))
            && self.state.session.recovery == crate::app::RecoveryState::Watching
            && self.state.session.recovery_attempt > 0
        {
            self.apply_action(
                Action::Service(ServiceAction::WatchModeChanged {
                    scope: self.state.effect_scope(),
                    mode: effective_mode,
                }),
                effects,
            );
        }

        match outcome {
            SequenceOutcome::Stale => unreachable!("stale outcomes return before reduction"),
            SequenceOutcome::Duplicate => {}
            SequenceOutcome::Applied(batch) => {
                self.apply_action(
                    Action::Service(ServiceAction::EventsApplied(batch)),
                    effects,
                );
            }
            SequenceOutcome::Gap {
                scope,
                session_id,
                expected,
                observed,
            } => {
                self.apply_action(
                    Action::Service(ServiceAction::SequenceGap {
                        scope,
                        session_id,
                        expected,
                        observed,
                    }),
                    effects,
                );
            }
        }
    }

    fn apply_completion(
        &mut self,
        completion: EffectCompletion,
        report: &mut CycleReport,
        effects: &mut Vec<Effect>,
    ) {
        let live = self.state.completion_is_active(&completion);
        if live {
            let reset_cursor = match &completion.result {
                EffectResult::SessionLoaded {
                    session_id,
                    applied_sequence,
                    ..
                }
                | EffectResult::SessionResynced {
                    session_id,
                    applied_sequence,
                    ..
                }
                | EffectResult::SubmitReconciled {
                    session_id,
                    applied_sequence,
                    ..
                }
                | EffectResult::Interrupted {
                    session_id,
                    applied_sequence,
                    ..
                }
                | EffectResult::ApprovalResponseFailed {
                    session_id,
                    applied_sequence,
                    ..
                } if self.state.session.selected_session_id.as_deref()
                    == Some(session_id.as_str()) =>
                {
                    Some(*applied_sequence)
                }
                _ => None,
            };
            if let Some(cursor) = reset_cursor {
                self.sequence = SequenceProcessor::new(completion.scope.clone(), cursor);
            }
        }

        if !self.apply_reducer(Action::EffectCompleted(completion), effects) {
            report.stale_completions += 1;
        }
    }

    fn apply_action(&mut self, action: Action, effects: &mut Vec<Effect>) -> CycleControl {
        match action {
            Action::Terminal(TerminalAction::QuitRequested) => CycleControl::Exit,
            Action::Terminal(TerminalAction::Resized { width, height }) => {
                self.terminal_size = Some((width, height));
                self.apply_reducer(
                    Action::Terminal(TerminalAction::Resized { width, height }),
                    effects,
                );
                self.redraw_pending = true;
                CycleControl::Continue
            }
            action => {
                self.apply_reducer(action, effects);
                CycleControl::Continue
            }
        }
    }

    fn apply_runtime_input(
        &mut self,
        input: RuntimeInput,
        effects: &mut Vec<Effect>,
    ) -> CycleControl {
        match input {
            RuntimeInput::Terminal(action) => self.apply_action(Action::Terminal(action), effects),
            RuntimeInput::Action(action) => self.apply_action(action, effects),
        }
    }

    fn apply_reducer(&mut self, action: Action, effects: &mut Vec<Effect>) -> bool {
        let old_scope = self.state.effect_scope();
        let reduction = reduce(&mut self.state, action);
        let new_scope = self.state.effect_scope();
        if old_scope != new_scope {
            self.sequence =
                SequenceProcessor::new(new_scope, self.state.conversation.applied_sequence);
            self.active_watch_id = None;
        }
        if reduction.state_changed && self.state.dirty != DirtyRegions::NONE {
            self.redraw_pending = true;
        }
        for effect in reduction.effects {
            self.register_effect(&effect);
            effects.push(effect);
        }
        reduction.state_changed
    }

    fn register_effect(&mut self, effect: &Effect) {
        if matches!(effect.kind, EffectKind::WatchEvents { .. }) {
            self.active_watch_id = Some(effect.id);
        }
    }

    fn all_sources_closed(&self) -> bool {
        self.queues.terminal_rx.is_closed()
            && self.queues.service_rx.is_closed()
            && self.queues.completion_rx.is_closed()
            && self.queues.timer_rx.has_changed().is_err()
    }

    fn record_report(&mut self, report: CycleReport) {
        self.stats.cycles += 1;
        self.stats.terminal_checks += report.terminal_checks;
        self.stats.completion_checks += report.completion_checks;
        self.stats.service_events += report.service_events as u64;
        self.stats.completions += report.completions;
        self.stats.timer_events += report.timer_events;
        self.stats.effects_dispatched += report.effects_dispatched;
        self.stats.draws += report.draws;
        self.stats.stale_service_batches += report.stale_service_batches;
        self.stats.stale_completions += report.stale_completions;
    }
}

const fn merge_control(current: CycleControl, next: CycleControl) -> CycleControl {
    if matches!(current, CycleControl::Exit) || matches!(next, CycleControl::Exit) {
        CycleControl::Exit
    } else {
        CycleControl::Continue
    }
}
