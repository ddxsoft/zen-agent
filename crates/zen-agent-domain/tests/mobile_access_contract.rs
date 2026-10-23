use zen_agent_domain::mobile_access::{OwnerKey, PageQuery, PublicTurnStatus};

#[test]
fn owner_identity_requires_all_three_nonempty_components() {
    assert!(OwnerKey::new("", "member", "instance").is_err());
    assert!(OwnerKey::new("https://issuer.example", " ", "instance").is_err());
    let a = OwnerKey::new("https://issuer.example", "member", "a").unwrap();
    let b = OwnerKey::new("https://issuer.example", "member", "b").unwrap();
    assert_ne!(a, b);
}

#[test]
fn cancelling_is_active_and_unconfirmed_interruption_remains_blocked() {
    assert!(PublicTurnStatus::Cancelling.is_active());
    assert!(!PublicTurnStatus::Succeeded.is_active());
    assert!(!PublicTurnStatus::Interrupted.is_active());
    assert!(PublicTurnStatus::Running.can_transition_to(PublicTurnStatus::Cancelling));
    assert!(!PublicTurnStatus::Succeeded.can_transition_to(PublicTurnStatus::Running));
    assert!(!PublicTurnStatus::Cancelled.can_transition_to(PublicTurnStatus::Succeeded));
}

#[test]
fn pagination_rejects_unbounded_queries() {
    assert!(PageQuery::new(0, None, None).is_err());
    assert!(PageQuery::new(101, None, None).is_err());
    assert!(PageQuery::new(20, None, None).is_ok());
}

#[test]
fn remote_errors_own_bounded_codes_without_exposing_remote_messages() {
    use zen_agent_domain::mobile_access::AccessError;
    let code = String::from("example_domain_failure");
    let error = AccessError::remote(&code, false).unwrap();
    drop(code);
    assert_eq!(error.code, "example_domain_failure");
    assert_eq!(error.status, 422);
    assert_eq!(
        AccessError::remote("result_too_large", false)
            .unwrap()
            .status,
        413
    );
    assert_eq!(
        AccessError::remote("temporarily_unavailable", true)
            .unwrap()
            .status,
        503
    );
    for bad in [
        "secret value",
        "https://untrusted.invalid",
        "line\nfeed",
        "",
        "UPPERCASE",
    ] {
        assert_eq!(
            AccessError::remote(bad, false).unwrap_err().code,
            "invalid_result"
        );
    }
}

#[test]
fn strict_json_rejects_duplicate_members_at_every_depth() {
    use zen_agent_domain::mobile_access::parse_json_strict;
    for bad in [
        r#"{"v":1,"v":2}"#,
        r#"{"items":[{"x":1,"x":2}]}"#,
        r#"{"a":1,"\u0061":2}"#,
    ] {
        assert!(parse_json_strict(bad).is_err());
    }
    let value =
        parse_json_strict(r#"{"value":0.9741978540146911,"nested":[null,true,1]}"#).unwrap();
    assert_eq!(
        value["value"].as_f64().unwrap().to_bits(),
        0.9741978540146911_f64.to_bits()
    );
}
