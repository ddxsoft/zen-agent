#[path = "support/m6_approval_count.rs"]
mod m6_approval_count;

use std::collections::BTreeMap;

use m6_approval_count::{
    count_scoped_approval_observations, parse_approval_count_corpus, ApprovalCountObservation,
};

const CORPUS: &str = include_str!("../../../scripts/fixtures/v0200-m6-approval-count.json");

#[test]
fn frozen_corpus_declares_exact_positive_sequence_and_negative_variants() {
    let corpus = parse_approval_count_corpus(CORPUS).expect("valid closed corpus");
    assert_eq!(corpus.schema_revision, "v0.20.0-m6-approval-count-v1");
    assert_eq!(
        corpus
            .steps
            .iter()
            .map(|step| (step.id.as_str(), step.expected_new_approvals))
            .collect::<Vec<_>>(),
        vec![("P1", 1), ("W1", 1), ("P2", 0), ("W2", 0)]
    );
    assert_eq!(corpus.negative_variants.len(), 6);
}

#[test]
fn count_filter_requires_exact_scope_family_and_unique_request_audit_identity() {
    let corpus = parse_approval_count_corpus(CORPUS).unwrap();
    let observations = vec![
        observation("P1", "constrained_snapshot_test", "request-p", "audit-p"),
        observation("P1", "constrained_snapshot_test", "request-p", "audit-p"),
        observation("W1", "brokered_workspace_write", "request-w", "audit-w"),
        ApprovalCountObservation {
            workspace_id: "other-workspace".to_owned(),
            ..observation("P2", "constrained_snapshot_test", "request-x", "audit-x")
        },
        ApprovalCountObservation {
            session_id: "other-session".to_owned(),
            ..observation("W2", "brokered_workspace_write", "request-y", "audit-y")
        },
        observation("P2", "wrong-family", "request-z", "audit-z"),
    ];

    let counts = count_scoped_approval_observations(&corpus, &observations).unwrap();
    assert_eq!(
        counts,
        BTreeMap::from([
            ("P1".to_owned(), 1),
            ("W1".to_owned(), 1),
            ("P2".to_owned(), 0),
            ("W2".to_owned(), 0),
        ])
    );
}

#[test]
fn malformed_or_widened_corpus_and_partial_identity_are_rejected() {
    let widened = CORPUS.replace("\"W2\"", "\"P2\"");
    assert!(parse_approval_count_corpus(&widened).is_err());

    let corpus = parse_approval_count_corpus(CORPUS).unwrap();
    let partial = vec![ApprovalCountObservation {
        audit_id: String::new(),
        ..observation("P1", "constrained_snapshot_test", "request-p", "audit-p")
    }];
    assert!(count_scoped_approval_observations(&corpus, &partial).is_err());
}

#[test]
fn conflicting_request_or_audit_identity_cannot_inflate_the_count() {
    let corpus = parse_approval_count_corpus(CORPUS).unwrap();
    let same_request = vec![
        observation("P1", "constrained_snapshot_test", "request-p", "audit-p"),
        observation(
            "P2",
            "constrained_snapshot_test",
            "request-p",
            "audit-other",
        ),
    ];
    assert!(count_scoped_approval_observations(&corpus, &same_request).is_err());

    let same_audit = vec![
        observation("P1", "constrained_snapshot_test", "request-p", "audit-p"),
        observation(
            "P2",
            "constrained_snapshot_test",
            "request-other",
            "audit-p",
        ),
    ];
    assert!(count_scoped_approval_observations(&corpus, &same_audit).is_err());
}

fn observation(
    step_id: &str,
    family: &str,
    request_id: &str,
    audit_id: &str,
) -> ApprovalCountObservation {
    ApprovalCountObservation {
        step_id: step_id.to_owned(),
        workspace_id: "workspace-m6-count".to_owned(),
        session_id: "session-m6-count".to_owned(),
        family: family.to_owned(),
        request_id: request_id.to_owned(),
        audit_id: audit_id.to_owned(),
    }
}
