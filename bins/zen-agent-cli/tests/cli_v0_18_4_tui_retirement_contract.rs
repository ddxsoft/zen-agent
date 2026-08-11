mod support;

use support::command::zen_command;

#[test]
fn removed_ui_flags_are_clap_usage_errors() {
    for args in [
        vec!["--ui", "legacy"],
        vec!["chat", "--ui", "legacy"],
        vec!["--view", "status"],
        vec!["chat", "--view", "chat"],
    ] {
        let output = zen_command("http://127.0.0.1:9")
            .args(args)
            .output()
            .expect("run zen");
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("unexpected argument '--ui'")
                || stderr.contains("unexpected argument '--view'"),
            "unexpected stderr: {stderr}"
        );
    }
}

#[test]
fn production_launch_source_contains_only_one_tui_target() {
    let resolver = include_str!("../src/launch/resolver.rs");
    let launch = include_str!("../src/launch/tui.rs");
    assert!(resolver.contains("LaunchTarget::Tui"));
    assert_eq!(launch.matches("zen_agent_tui::launch(").count(), 1);
    for forbidden in [
        "DefaultUiPolicy",
        "ExplicitUi",
        "LegacyTui",
        "NextTui",
        "TuiTarget",
        "LegacyLaunchOptions",
        "std::process::Command",
    ] {
        assert!(
            !format!("{resolver}\n{launch}").contains(forbidden),
            "found {forbidden}"
        );
    }
}
