use serde::{Deserialize, Serialize};
use zen_agent_domain::{
    canonical_bytes, canonical_set, domain_digest, CanonicalInteger, CanonicalJsonValue,
    SecurityDigest, BACKEND_ATTESTATION_DOMAIN_V1, EXECUTION_PLAN_DOMAIN_V1,
    EXECUTION_REQUEST_DOMAIN_V1, GRANT_SCOPE_DOMAIN_V1,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Fixture {
    schema_revision: String,
    vectors: Vec<Vector>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Vector {
    id: String,
    domain: String,
    canonical: String,
    digest: String,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixtures/v0200-m1-canonical-vectors.json"))
        .expect("valid canonical fixture")
}

fn from_json(value: serde_json::Value) -> CanonicalJsonValue {
    match value {
        serde_json::Value::Bool(value) => CanonicalJsonValue::Bool(value),
        serde_json::Value::Number(value) => CanonicalJsonValue::Integer(
            CanonicalInteger::new(value.as_i64().expect("fixture integer")).unwrap(),
        ),
        serde_json::Value::String(value) => CanonicalJsonValue::String(value),
        serde_json::Value::Array(values) => {
            CanonicalJsonValue::Array(values.into_iter().map(from_json).collect())
        }
        serde_json::Value::Object(values) => CanonicalJsonValue::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, from_json(value)))
                .collect(),
        ),
        serde_json::Value::Null => panic!("null is outside the canonical model"),
    }
}

#[test]
fn domain_constants_are_frozen() {
    assert_eq!(EXECUTION_PLAN_DOMAIN_V1, "zen-agent/execution-plan/v1");
    assert_eq!(GRANT_SCOPE_DOMAIN_V1, "zen-agent/grant-scope/v1");
    assert_eq!(
        EXECUTION_REQUEST_DOMAIN_V1,
        "zen-agent/execution-request/v1"
    );
    assert_eq!(
        BACKEND_ATTESTATION_DOMAIN_V1,
        "zen-agent/backend-attestation/v1"
    );
}

#[test]
fn golden_vectors_freeze_canonical_bytes_and_domain_digests() {
    let fixture = fixture();
    assert_eq!(fixture.schema_revision, "v0.20.0-m1-canonical-v1");

    for vector in fixture.vectors {
        let json: serde_json::Value = serde_json::from_str(&vector.canonical).unwrap();
        let value = from_json(json);
        assert_eq!(
            canonical_bytes(&value).unwrap(),
            vector.canonical.as_bytes(),
            "canonical bytes changed for {}",
            vector.id
        );
        assert_eq!(
            domain_digest(&vector.domain, vector.canonical.as_bytes())
                .unwrap()
                .as_str(),
            vector.digest,
            "domain digest changed for {}",
            vector.id
        );
    }
}

#[test]
fn fixture_serialization_reload_is_stable() {
    let loaded = fixture();
    let encoded = serde_json::to_string(&loaded).unwrap();
    let reloaded: Fixture = serde_json::from_str(&encoded).unwrap();
    assert_eq!(loaded, reloaded);
}

#[test]
fn object_keys_use_utf16_order_and_duplicate_keys_fail() {
    let ordered = CanonicalJsonValue::Object(vec![
        ("\u{fffd}".to_owned(), CanonicalJsonValue::Bool(true)),
        ("\u{1f600}".to_owned(), CanonicalJsonValue::Bool(false)),
    ]);
    assert_eq!(
        String::from_utf8(canonical_bytes(&ordered).unwrap()).unwrap(),
        "{\"😀\":false,\"�\":true}"
    );

    let duplicate = CanonicalJsonValue::Object(vec![
        ("a".to_owned(), CanonicalJsonValue::Bool(true)),
        ("a".to_owned(), CanonicalJsonValue::Bool(false)),
    ]);
    assert!(canonical_bytes(&duplicate).is_err());
    assert!(canonical_bytes(&CanonicalJsonValue::Object(vec![(
        "bad\nkey".to_owned(),
        CanonicalJsonValue::Bool(true),
    )]))
    .is_err());
}

#[test]
fn canonical_model_has_no_null_or_float_and_sets_sort_by_bytes() {
    let set = canonical_set(vec![
        CanonicalJsonValue::String("雪".to_owned()),
        CanonicalJsonValue::String("b".to_owned()),
        CanonicalJsonValue::String("a".to_owned()),
    ])
    .unwrap();
    assert_eq!(
        String::from_utf8(canonical_bytes(&set).unwrap()).unwrap(),
        "[\"a\",\"b\",\"雪\"]"
    );
    assert!(canonical_set(vec![
        CanonicalJsonValue::String("same".to_owned()),
        CanonicalJsonValue::String("same".to_owned()),
    ])
    .is_err());
}

#[test]
fn safe_integer_endpoints_and_security_digest_syntax_are_exact() {
    let extremes = CanonicalJsonValue::Array(vec![
        CanonicalJsonValue::Integer(CanonicalInteger::new(-9_007_199_254_740_991).unwrap()),
        CanonicalJsonValue::Integer(CanonicalInteger::new(9_007_199_254_740_991).unwrap()),
    ]);
    assert_eq!(
        canonical_bytes(&extremes).unwrap(),
        b"[-9007199254740991,9007199254740991]"
    );
    assert!(CanonicalInteger::new(-9_007_199_254_740_992).is_err());
    assert!(CanonicalInteger::new(9_007_199_254_740_992).is_err());

    let valid = format!("sha256:{}", "a".repeat(64));
    assert_eq!(SecurityDigest::parse(&valid).unwrap().as_str(), valid);
    assert!(SecurityDigest::parse(format!("sha256:{}", "A".repeat(64))).is_err());
    assert!(SecurityDigest::parse(format!("sha256:{}", "a".repeat(63))).is_err());
    assert!(SecurityDigest::parse(format!("SHA256:{}", "a".repeat(64))).is_err());
}

#[test]
fn nested_objects_and_control_characters_are_canonicalized() {
    let first = CanonicalJsonValue::Object(vec![
        (
            "z".to_owned(),
            CanonicalJsonValue::Object(vec![
                (
                    "b".to_owned(),
                    CanonicalJsonValue::String("line\n\t\u{0008}".to_owned()),
                ),
                ("a".to_owned(), CanonicalJsonValue::Bool(true)),
            ]),
        ),
        ("a".to_owned(), CanonicalJsonValue::Bool(false)),
    ]);
    let second = CanonicalJsonValue::Object(vec![
        ("a".to_owned(), CanonicalJsonValue::Bool(false)),
        (
            "z".to_owned(),
            CanonicalJsonValue::Object(vec![
                ("a".to_owned(), CanonicalJsonValue::Bool(true)),
                (
                    "b".to_owned(),
                    CanonicalJsonValue::String("line\n\t\u{0008}".to_owned()),
                ),
            ]),
        ),
    ]);
    assert_eq!(
        canonical_bytes(&first).unwrap(),
        canonical_bytes(&second).unwrap()
    );
    assert_eq!(
        String::from_utf8(canonical_bytes(&first).unwrap()).unwrap(),
        "{\"a\":false,\"z\":{\"a\":true,\"b\":\"line\\n\\t\\b\"}}"
    );
}

#[test]
fn absent_and_explicit_default_fields_remain_distinct() {
    let fixture = fixture();
    let absent = fixture
        .vectors
        .iter()
        .find(|vector| vector.id == "absent_optional_field")
        .unwrap();
    let explicit = fixture
        .vectors
        .iter()
        .find(|vector| vector.id == "explicit_default_field")
        .unwrap();
    assert_ne!(absent.canonical, explicit.canonical);
    assert_ne!(absent.digest, explicit.digest);
}

#[test]
fn canonical_limits_fail_closed() {
    let mut depth_64 = CanonicalJsonValue::Bool(true);
    for _ in 0..63 {
        depth_64 = CanonicalJsonValue::Array(vec![depth_64]);
    }
    assert!(canonical_bytes(&depth_64).is_ok());
    let depth_65 = CanonicalJsonValue::Array(vec![depth_64]);
    assert!(canonical_bytes(&depth_65).is_err());

    let too_many_nodes =
        CanonicalJsonValue::Array((0..4096).map(|_| CanonicalJsonValue::Bool(true)).collect());
    assert!(canonical_bytes(&too_many_nodes).is_err());

    let too_many_members = CanonicalJsonValue::Object(
        (0..1025)
            .map(|index| (format!("key-{index:04}"), CanonicalJsonValue::Bool(true)))
            .collect(),
    );
    assert!(canonical_bytes(&too_many_members).is_err());

    let too_large = CanonicalJsonValue::String("x".repeat(65_536));
    assert!(canonical_bytes(&too_large).is_err());
    assert!(domain_digest(EXECUTION_PLAN_DOMAIN_V1, &[]).is_err());
    assert!(domain_digest(EXECUTION_PLAN_DOMAIN_V1, &vec![b'x'; 65_537]).is_err());
}
