use zen_agent_tui::ui::{InteractiveChatState, render_interactive_chat_to_string};
fn main() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    state.transcript_lines = vec![
        "user: 项目有哪些技能可用".to_owned(),
        "assistant: native.fs.read native.fs.write native.shell.run native.echo these tools are available in the current workspace and can be used for file reads, file writes, shell execution, and echo responses".to_owned(),
        "user: 介绍一下自己".to_owned(),
    ];
    let rendered = render_interactive_chat_to_string(&state, 100, 20);
    println!("{rendered}");
}
