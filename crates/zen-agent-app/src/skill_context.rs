use zen_agent_domain::SkillContextBlock;

pub(crate) fn render_skill_context(blocks: &[SkillContextBlock]) -> String {
    if blocks.is_empty() {
        return String::new();
    }

    let mut rendered = String::from("\n\nLoaded skill blocks:\n");
    for block in blocks {
        rendered.push_str(&format!("- {}: {}\n", block.title, block.content));
    }
    rendered
}
