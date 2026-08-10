use std::collections::HashSet;

use zen_agent_cli::compatibility::{MigrationDisposition, COMMAND_MIGRATIONS};

const INVENTORY: &str = include_str!("fixtures/boundary/v0.18.3-m1-root-command-inventory.txt");

fn historical_inventory() -> Vec<&'static str> {
    INVENTORY
        .lines()
        .skip_while(|line| !line.is_empty())
        .skip(1)
        .filter(|line| !line.is_empty())
        .collect()
}

#[test]
fn migration_manifest_covers_the_frozen_root_inventory_exactly_once() {
    let inventory = historical_inventory();
    assert_eq!(inventory.len(), 53, "frozen historical inventory drifted");
    assert_eq!(COMMAND_MIGRATIONS.len(), inventory.len());

    let variants = COMMAND_MIGRATIONS
        .iter()
        .map(|row| row.historical_variant)
        .collect::<Vec<_>>();
    assert_eq!(variants, inventory, "manifest must preserve source order");
    assert_eq!(
        variants.iter().copied().collect::<HashSet<_>>().len(),
        variants.len(),
        "historical variants must be unique"
    );
    assert!(
        COMMAND_MIGRATIONS
            .iter()
            .all(|row| !row.historical_path.is_empty()
                && !row.canonical_path.is_empty()
                && !row.argument_policy.is_empty()),
        "every manifest row needs one path and an argument policy"
    );
}

#[test]
fn deprecated_rows_share_the_frozen_warning_and_removal_contract() {
    let mut deprecated = 0;
    for row in COMMAND_MIGRATIONS {
        if let MigrationDisposition::Deprecated(mapping) = &row.disposition {
            deprecated += 1;
            assert_eq!(mapping.warning_code, "ZEN0183_DEPRECATED_COMMAND");
            assert_eq!(mapping.replacement, row.canonical_path);
            assert_eq!(mapping.removal, "v0.18.4");
        }
    }
    assert_eq!(deprecated, 46);
}

#[test]
fn milestone_named_legacy_paths_have_direct_characterization() {
    let expected = [
        ("Prompt", "prompt", "ask"),
        ("StartSession", "start-session", "session create"),
        ("InspectSession", "inspect-session", "session inspect"),
        ("Transcript", "transcript", "session transcript"),
        ("InterruptSession", "interrupt-session", "session interrupt"),
        ("ResumeSession", "resume-session", "session resume"),
        ("Tasks", "tasks", "task list"),
        ("InspectTask", "inspect-task", "task inspect"),
        ("CancelTask", "cancel-task", "task cancel"),
        ("WatchTask", "watch-task", "task watch"),
        ("Status", "status", "ops status"),
        ("Doctor", "doctor", "ops doctor"),
        ("Readiness", "readiness", "ops readiness"),
        ("Diagnostics", "diagnostics", "ops diagnostics"),
        ("Approve", "approve", "ops approval approve"),
        ("Deny", "deny", "ops approval deny"),
    ];

    for (variant, historical, canonical) in expected {
        let row = COMMAND_MIGRATIONS
            .iter()
            .find(|row| row.historical_variant == variant)
            .unwrap_or_else(|| panic!("missing manifest row for {variant}"));
        assert_eq!(row.historical_path, historical);
        assert_eq!(row.canonical_path, canonical);
        assert!(matches!(
            row.disposition,
            MigrationDisposition::Deprecated(_)
        ));
    }
}
