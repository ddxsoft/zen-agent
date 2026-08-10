use crate::dispatch::CommandOutcome;

pub fn encode(outcome: &CommandOutcome) -> String {
    outcome.payload.human.clone()
}

