use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolExecutionMode {
    Native,
    LegacyCompat,
}

impl ToolExecutionMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Native => "NATIVE",
            Self::LegacyCompat => "LEGACY_COMPAT",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolInputSchema {
    pub required_fields: Vec<ToolInputField>,
}

impl ToolInputSchema {
    pub fn object(fields: Vec<(String, String)>) -> Self {
        Self {
            required_fields: fields
                .into_iter()
                .map(|(name, value_type)| ToolInputField { name, value_type })
                .collect(),
        }
    }

    pub fn requires_field(&self, name: &str) -> bool {
        self.required_fields.iter().any(|field| field.name == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolInputField {
    pub name: String,
    pub value_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub execution_mode: ToolExecutionMode,
    pub input_schema: ToolInputSchema,
    pub is_high_frequency: bool,
}

impl ToolSpec {
    pub fn native(
        name: impl Into<String>,
        description: impl Into<String>,
        input_schema: ToolInputSchema,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            execution_mode: ToolExecutionMode::Native,
            input_schema,
            is_high_frequency: true,
        }
    }

    pub fn legacy_compat(
        name: impl Into<String>,
        description: impl Into<String>,
        input_schema: ToolInputSchema,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            execution_mode: ToolExecutionMode::LegacyCompat,
            input_schema,
            is_high_frequency: false,
        }
    }
}
