use crate::effect::{Effect, EffectCompletion, EffectId, EffectKind, EffectScope};

use super::AppState;

impl AppState {
    fn allocate_effect_id(&mut self) -> EffectId {
        debug_assert!(self.can_issue_effects(1));
        let id = EffectId(self.session.next_effect_id);
        self.session.next_effect_id = self
            .session
            .next_effect_id
            .checked_add(1)
            .expect("reducer checks effect identity capacity before issuing");
        id
    }

    pub(crate) fn issue_session_effect(&mut self, kind: EffectKind) -> Effect {
        let id = self.allocate_effect_id();
        self.session.active_effects.insert(id);
        Effect::new(id, self.effect_scope(), kind)
    }

    pub(crate) fn issue_root_effect(&mut self, kind: EffectKind) -> Effect {
        let id = self.allocate_effect_id();
        if matches!(kind, EffectKind::ListSessions) {
            if let Some(previous) = self.session.latest_sessions_effect.replace(id) {
                self.session.active_root_effects.remove(&previous);
            }
        }
        self.session.active_root_effects.insert(id);
        Effect::new(id, EffectScope::root(), kind)
    }

    pub(crate) fn completion_is_active(&self, completion: &EffectCompletion) -> bool {
        if self.session.active_root_effects.contains(&completion.id) {
            let latest_list_matches = if completion.result.is_sessions_listed() {
                self.session.latest_sessions_effect == Some(completion.id)
            } else {
                true
            };
            return latest_list_matches
                && self.session.active_root_effects.contains(&completion.id);
        }

        completion.scope == self.effect_scope()
            && self.session.active_effects.contains(&completion.id)
    }

    pub(crate) fn effect_is_active(&self, id: EffectId, scope: &EffectScope) -> bool {
        if self.session.active_root_effects.contains(&id) {
            self.session.active_root_effects.contains(&id)
        } else {
            scope == &self.effect_scope() && self.session.active_effects.contains(&id)
        }
    }

    pub(crate) fn retire_effect(&mut self, id: EffectId) -> bool {
        let retired_session = self.session.active_effects.remove(&id);
        let retired_root = self.session.active_root_effects.remove(&id);
        if self.session.latest_sessions_effect == Some(id) {
            self.session.latest_sessions_effect = None;
        }
        retired_session || retired_root
    }
}
