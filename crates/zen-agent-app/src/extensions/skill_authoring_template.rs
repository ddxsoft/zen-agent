use serde::Serialize;

use super::skill_authoring::ValidatedCreateSkillPackageRequest;

const TEMPLATE_BODY: &str = r#"# Purpose

Describe the outcome this skill helps produce.

# When to use

Describe the situations that should trigger this skill.

# Instructions

1. State the inputs and constraints.
2. Perform the workflow in verifiable steps.
3. Report the result and remaining risks.

# Examples

- Add a concrete invocation and expected outcome.
"#;

#[derive(Serialize)]
struct SkillPackageTemplateFrontmatter<'a> {
    name: &'a str,
    description: &'a str,
    version: &'static str,
    category: &'a str,
    tags: &'a [String],
}

pub fn render_skill_package_template(request: &ValidatedCreateSkillPackageRequest) -> Vec<u8> {
    let category = request.category().unwrap_or("general");
    let frontmatter = SkillPackageTemplateFrontmatter {
        name: request.name(),
        description: request.description(),
        version: "0.1.0",
        category,
        tags: request.tags(),
    };
    let yaml = serde_yaml::to_string(&frontmatter).expect("template frontmatter serializes");
    format!(
        "---\n{}---\n\n{}",
        yaml.replace("\r\n", "\n"),
        TEMPLATE_BODY
    )
    .into_bytes()
}
