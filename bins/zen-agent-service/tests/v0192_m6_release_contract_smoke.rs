const CANDIDATE: &str =
    include_str!("../../../docs/plans/v0.19.2/templates/v0192-m6-candidate-manifest.template.json");
const GATES: &str =
    include_str!("../../../docs/plans/v0.19.2/templates/v0192-m6-gate-results.template.json");
const INDEX: &str =
    include_str!("../../../docs/plans/v0.19.2/templates/v0192-m6-evidence-index.template.json");
const DECISION: &str =
    include_str!("../../../docs/plans/v0.19.2/templates/v0192-m6-release-decision.template.json");
const GUIDE: &str = include_str!(
    "../../../docs/plans/v0.19.2/2026-09-04-zen-agent-v0.19.2-m6-qualification-operator-guide.md"
);

#[test]
fn m6_release_templates_are_explicit_and_safe() {
    for template in [CANDIDATE, GATES, INDEX, DECISION] {
        assert!(template.contains("schema_revision"));
        assert!(!template.to_ascii_lowercase().contains("api_key"));
        assert!(!template.to_ascii_lowercase().contains("authorization"));
    }
    assert!(GUIDE.contains("不得自动重跑或补样"));
    assert!(GUIDE.contains("不发布"));
}
