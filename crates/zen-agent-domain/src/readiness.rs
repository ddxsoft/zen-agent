use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReadinessState {
    Ready,
    Warning,
    Blocked,
}

impl ReadinessState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Warning => "warning",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReadinessCheckCategory {
    Profile,
    Provider,
    Channel,
    Credential,
    Hook,
    Prompt,
    Tools,
    Skills,
    Policy,
    Sandbox,
    Budget,
    Shell,
    Path,
    Diagnostics,
}

impl ReadinessCheckCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Profile => "profile",
            Self::Provider => "provider",
            Self::Channel => "channel",
            Self::Credential => "credential",
            Self::Hook => "hook",
            Self::Prompt => "prompt",
            Self::Tools => "tools",
            Self::Skills => "skills",
            Self::Policy => "policy",
            Self::Sandbox => "sandbox",
            Self::Budget => "budget",
            Self::Shell => "shell",
            Self::Path => "path",
            Self::Diagnostics => "diagnostics",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReadinessSideEffectMode {
    None,
}

impl ReadinessSideEffectMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
        }
    }
}
