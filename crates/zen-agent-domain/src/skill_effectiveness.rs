use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

macro_rules! string_code {
    ($name:ident { $($variant:ident => $value:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum $name {
            $($variant,)+
            Unknown(String),
        }

        impl $name {
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $value,)+
                    Self::Unknown(value) => value,
                }
            }

            fn from_string(value: String) -> Self {
                match value.as_str() {
                    $($value => Self::$variant,)+
                    _ => Self::Unknown(value),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                String::deserialize(deserializer).map(Self::from_string)
            }
        }
    };
}

string_code!(SkillFeedbackSignalKind {
    Recommended => "skill.feedback.recommended",
    Selected => "skill.feedback.selected",
    Attached => "skill.feedback.attached",
    Skipped => "skill.feedback.skipped",
    TaskSucceeded => "skill.feedback.task_succeeded",
    TaskFailed => "skill.feedback.task_failed",
    OperatorHelpful => "skill.feedback.operator_helpful",
    OperatorUnhelpful => "skill.feedback.operator_unhelpful",
    OperatorNeedsReview => "skill.feedback.operator_needs_review",
});

string_code!(SkillEffectivenessPosture {
    InsufficientData => "skill.effectiveness.insufficient_data",
    Healthy => "skill.effectiveness.healthy",
    NeedsReview => "skill.effectiveness.needs_review",
    ConsiderDisable => "skill.effectiveness.consider_disable",
});
