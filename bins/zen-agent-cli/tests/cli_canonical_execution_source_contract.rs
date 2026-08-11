fn workspace() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|path| path.parent())
        .expect("workspace root")
        .to_owned()
}

fn assert_dispatch_files_exclude(files: &[&str], forbidden: &[&str]) {
    let root = workspace().join("bins/zen-agent-cli/src/dispatch");
    for path in files {
        let body = std::fs::read_to_string(root.join(path)).expect("read dispatch source");
        for symbol in forbidden {
            let retained = body.match_indices(symbol).any(|(index, _)| {
                index == 0
                    || body[..index].chars().next_back().is_some_and(|character| {
                        !character.is_ascii_alphanumeric() && character != '_'
                    })
            });
            assert!(!retained, "{path} retains {symbol}");
        }
    }
}

#[test]
fn conversation_session_task_dispatch_has_no_deprecated_root_fallback() {
    let forbidden = [
        "Command::StartSession",
        "Command::Prompt",
        "Command::InspectSession",
        "Command::Transcript",
        "Command::InterruptSession",
        "Command::ResumeSession",
        "Command::WatchEvents",
        "Command::Tasks",
        "Command::TaskGraph",
        "Command::InspectTask",
        "Command::CancelTask",
        "Command::WatchTask",
        "legacy_outcome",
    ];
    assert_dispatch_files_exclude(&["chat.rs", "session.rs", "task.rs", "call.rs"], &forbidden);
}

#[test]
fn resource_dispatch_has_no_deprecated_root_fallback() {
    let forbidden = [
        "Command::Extensions",
        "Command::Registry",
        "Command::ExecutableSource",
        "Command::SkillPackages",
        "Command::Skills",
        "Command::SkillCandidates",
        "Command::LearningIntents",
        "Command::SkillLifecycle",
        "Command::GatewaySend",
        "legacy_outcome",
    ];
    assert_dispatch_files_exclude(
        &[
            "skills.rs",
            "mcp.rs",
            "channels.rs",
            "knowledge.rs",
            "scheduler.rs",
        ],
        &forbidden,
    );
}

#[test]
fn ops_and_config_dispatch_have_no_deprecated_root_fallback() {
    let forbidden = [
        "Command::Status",
        "Command::Doctor",
        "Command::Approve",
        "Command::Deny",
        "Command::Compatibility",
        "Command::Models",
        "Command::ProviderStatus",
        "Command::ProviderProfiles",
        "Command::ProviderCheck",
        "Command::Runtime",
        "Command::Dependency",
        "Command::ExternalSourceTrust",
        "Command::Readiness",
        "Command::SwitchModel",
        "Command::SwitchProviderProfile",
        "Command::Stewardship",
        "Command::MemoryEvidence",
        "Command::Memory",
        "Command::Autonomy",
        "Command::Diagnostics",
        "Command::RememberedApprovals",
        "Command::RevokeRememberedApproval",
        "Command::Profile",
        "legacy_outcome",
    ];
    assert_dispatch_files_exclude(
        &[
            "ops.rs",
            "config.rs",
            "approval.rs",
            "autonomy.rs",
            "diagnostics.rs",
            "memory.rs",
            "profile.rs",
            "provider.rs",
            "stewardship.rs",
            "sources.rs",
        ],
        &forbidden,
    );
}
