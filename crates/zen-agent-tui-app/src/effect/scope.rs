#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EffectId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EffectScope {
    pub generation: u64,
    pub session_id: Option<String>,
}

impl EffectScope {
    pub const fn root() -> Self {
        Self {
            generation: 0,
            session_id: None,
        }
    }
}
