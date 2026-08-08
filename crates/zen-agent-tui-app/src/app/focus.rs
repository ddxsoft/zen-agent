#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FocusTarget {
    Sessions,
    Conversation,
    Context,
    #[default]
    Composer,
}

impl FocusTarget {
    pub const fn next(self) -> Self {
        match self {
            Self::Sessions => Self::Conversation,
            Self::Conversation => Self::Context,
            Self::Context => Self::Composer,
            Self::Composer => Self::Sessions,
        }
    }

    pub const fn previous(self) -> Self {
        match self {
            Self::Sessions => Self::Composer,
            Self::Conversation => Self::Sessions,
            Self::Context => Self::Conversation,
            Self::Composer => Self::Context,
        }
    }
}
