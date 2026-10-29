use zen_agent_domain::{
    validate_vector, EmbeddingIdentity, SemanticCalibration, SemanticPartition,
};

#[test]
fn semantic_calibration_is_monotonic_identity_bound_and_bounded() {
    let mut c = SemanticCalibration {
        identity_digest: identity().fingerprint(),
        revision: 3,
        knots: vec![(0, 0), (900_000, 100), (950_000, 900), (1_000_000, 1000)],
    };
    assert_eq!(c.normalize(925_000).unwrap(), 500);
    assert!(c.normalize(1_000_001).is_err());
    let digest = c.digest().unwrap();
    c.identity_digest = "c".repeat(64);
    assert_ne!(c.digest().unwrap(), digest);
    c.knots[1].1 = 950;
    assert!(c.validate().is_err());
    c.knots[1].1 = 100;
    c.knots[1].0 = 0;
    assert!(c.validate().is_err());
}

fn identity() -> EmbeddingIdentity {
    EmbeddingIdentity {
        model_id: "intfloat/multilingual-e5-small".into(),
        model_revision: "a".repeat(40),
        weights_sha256: "a".repeat(64),
        tokenizer_sha256: "b".repeat(64),
        dimensions: 384,
        preprocessing_revision: 1,
        chunk_revision: 1,
        pooling_revision: 1,
        runtime_revision: "ort-1.22.0/adapter-1".into(),
    }
}

#[test]
fn identity_changes_on_tokenizer_or_weights() {
    let original = identity();
    let mut changed = original.clone();
    changed.tokenizer_sha256 = "c".repeat(64);
    assert_ne!(original.fingerprint(), changed.fingerprint());
    changed = original.clone();
    changed.weights_sha256 = "c".repeat(64);
    assert_ne!(original.fingerprint(), changed.fingerprint());
    changed = original.clone();
    changed.runtime_revision.push('2');
    assert_ne!(original.fingerprint(), changed.fingerprint());
    // Length delimiters keep field boundaries unambiguous.
    let mut a = original.clone();
    a.model_id = "ab".into();
    a.model_revision = "c".into();
    let mut b = a.clone();
    b.model_id = "a".into();
    b.model_revision = "bc".into();
    assert_ne!(a.fingerprint(), b.fingerprint());
}

#[test]
fn vector_rejects_nonfinite_or_wrong_dimension() {
    for invalid in [
        vec![f32::NAN; 384],
        vec![f32::INFINITY; 384],
        vec![0.; 384],
        vec![1.; 383],
        vec![1.; 384],
    ] {
        assert!(validate_vector(&invalid, 384).is_err());
    }
    let mut unit = vec![0.; 384];
    unit[0] = 1.;
    validate_vector(&unit, 384).unwrap();
    assert!(validate_vector(&unit, 383).is_err());
}

#[test]
fn identity_and_partition_validate_at_deserialization() -> anyhow::Result<()> {
    let original = identity();
    original.validate()?;
    assert_eq!(
        serde_json::from_value::<EmbeddingIdentity>(serde_json::to_value(&original)?)?,
        original
    );
    for (key, value) in [
        ("dimensions", serde_json::json!(383)),
        ("weights_sha256", serde_json::json!("x".repeat(64))),
        ("model_revision", serde_json::json!("main")),
    ] {
        let mut invalid = serde_json::to_value(&original)?;
        invalid[key] = value;
        assert!(serde_json::from_value::<EmbeddingIdentity>(invalid).is_err());
    }
    for invalid in [
        "",
        "WORKSPACE:",
        "SESSION:abc",
        "WORKSPACE:a\n",
        "USER:other",
    ] {
        assert!(SemanticPartition::parse(invalid).is_err());
    }
    assert_eq!(SemanticPartition::parse("USER")?.key, "USER");
    assert_eq!(SemanticPartition::workspace("w1")?.key, "WORKSPACE:w1");
    Ok(())
}
