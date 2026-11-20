use std::collections::BTreeMap;
use zen_agent_domain::{
    FrontierFactSection, FrontierFactSeed, FrontierFactSourceKind, SanitizedFactSeed,
    SanitizedReferenceSeed, SemanticFactClassification, SemanticFoldFallbackReason,
    SemanticFoldPolicy, SemanticRenderInput, SourceSequenceRange, SEMANTIC_RENDER_SCHEMA_REVISION,
};

pub fn classify_semantic_seed(seed: &FrontierFactSeed) -> SemanticFactClassification {
    match seed.source_kind {
        FrontierFactSourceKind::RawToolPayload => return SemanticFactClassification::Secret,
        FrontierFactSourceKind::LegacyProjection => return SemanticFactClassification::Unknown,
        _ => {}
    }
    let lower = seed.value.to_ascii_lowercase();
    if [
        "authorization:",
        "bearer ",
        "api_key",
        "api-key",
        "x-api-key:",
        "cookie:",
        "set-cookie:",
        "begin private key",
        "tool_call_id",
        "runtime_events",
        "provider_response",
        "password",
        "client_secret",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        return SemanticFactClassification::Secret;
    }
    if ["email", "phone", "contact", "address", "personal"]
        .iter()
        .any(|marker| lower.contains(marker))
    {
        return SemanticFactClassification::Personal;
    }
    if ["confidential", "internal only", "nda"]
        .iter()
        .any(|marker| lower.contains(marker))
    {
        return SemanticFactClassification::Confidential;
    }
    if seed.source_kind == FrontierFactSourceKind::RuntimeEventProjection
        && seed.stable_key.starts_with("shareable.")
    {
        return SemanticFactClassification::Shareable;
    }
    let trimmed = seed.value.trim();
    if (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'))
        || (trimmed.starts_with('<') && trimmed.ends_with('>'))
    {
        return SemanticFactClassification::Unknown;
    }
    if (seed.stable_key == "runtime_history" || seed.stable_key.starts_with("shareable."))
        && matches!(
            seed.source_kind,
            FrontierFactSourceKind::UserMessage
                | FrontierFactSourceKind::AssistantMessage
                | FrontierFactSourceKind::MaterialToolOutcome
                | FrontierFactSourceKind::RuntimeEventProjection
        )
    {
        SemanticFactClassification::Shareable
    } else {
        SemanticFactClassification::Unknown
    }
}

pub fn extract_semantic_render_input(
    selected_range: SourceSequenceRange,
    seeds: &[FrontierFactSeed],
    policy: &SemanticFoldPolicy,
) -> Result<SemanticRenderInput, SemanticFoldFallbackReason> {
    selected_range
        .validate()
        .map_err(|_| SemanticFoldFallbackReason::RangeDrift)?;
    let mut selected = BTreeMap::<String, &FrontierFactSeed>::new();
    for seed in seeds {
        let overlaps = seed.source_range.end >= selected_range.start
            && seed.source_range.start <= selected_range.end;
        let contained = seed.source_range.start >= selected_range.start
            && seed.source_range.end <= selected_range.end;
        if overlaps && !contained {
            return Err(SemanticFoldFallbackReason::RangeDrift);
        }
        if !contained {
            continue;
        }
        if classify_semantic_seed(seed) != SemanticFactClassification::Shareable {
            return Err(SemanticFoldFallbackReason::ClassificationDenied);
        }
        if seed
            .value
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t'))
        {
            return Err(SemanticFoldFallbackReason::SanitizerUncertain);
        }
        let replace = selected.get(&seed.stable_key).is_none_or(|current| {
            (seed.source_range.end, seed.value.as_str())
                > (current.source_range.end, current.value.as_str())
        });
        if replace {
            selected.insert(seed.stable_key.clone(), seed);
        }
    }
    let mut input = SemanticRenderInput {
        schema_revision: SEMANTIC_RENDER_SCHEMA_REVISION,
        source_range: selected_range,
        goal: None,
        constraints: vec![],
        decisions: vec![],
        completed_work: vec![],
        remaining_work: vec![],
        material_outcomes: vec![],
        errors_and_risks: vec![],
        durable_references: vec![],
    };
    for seed in selected.into_values() {
        let key = truncate_utf8(seed.stable_key.trim(), policy.seed_max_bytes);
        let value = sanitize(&seed.value, policy.seed_max_bytes);
        if key.is_empty() || value.is_empty() {
            return Err(SemanticFoldFallbackReason::SanitizerUncertain);
        }
        let fact = SanitizedFactSeed {
            stable_key: key.clone(),
            value: value.clone(),
        };
        match seed.section {
            FrontierFactSection::Goal => {
                if input
                    .goal
                    .as_ref()
                    .is_none_or(|current| current.stable_key < key)
                {
                    input.goal = Some(fact);
                }
            }
            FrontierFactSection::Constraints => input.constraints.push(fact),
            FrontierFactSection::Decisions => input.decisions.push(fact),
            FrontierFactSection::CompletedWork => input.completed_work.push(fact),
            FrontierFactSection::RemainingWork => input.remaining_work.push(fact),
            FrontierFactSection::MaterialToolOutcomes => input.material_outcomes.push(fact),
            FrontierFactSection::ErrorsAndRisks => input.errors_and_risks.push(fact),
            FrontierFactSection::DurableReferences => {
                input.durable_references.push(SanitizedReferenceSeed {
                    stable_key: key,
                    reference: value,
                })
            }
        }
    }
    sort_input(&mut input);
    input
        .validate()
        .map_err(|_| SemanticFoldFallbackReason::SanitizerUncertain)?;
    if serde_json::to_vec(&input)
        .map_err(|_| SemanticFoldFallbackReason::SanitizerUncertain)?
        .len()
        > policy.outbound_input_max_bytes
    {
        return Err(SemanticFoldFallbackReason::InputOversize);
    }
    Ok(input)
}

fn sanitize(value: &str, max_bytes: usize) -> String {
    truncate_utf8(
        value
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .trim(),
        max_bytes,
    )
}
fn truncate_utf8(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_owned();
    }
    let mut end = max_bytes;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}
fn sort_input(input: &mut SemanticRenderInput) {
    for section in [
        &mut input.constraints,
        &mut input.decisions,
        &mut input.completed_work,
        &mut input.remaining_work,
        &mut input.material_outcomes,
        &mut input.errors_and_risks,
    ] {
        section.sort_by(|a, b| a.stable_key.cmp(&b.stable_key));
    }
    input
        .durable_references
        .sort_by(|a, b| a.stable_key.cmp(&b.stable_key));
}

#[cfg(test)]
mod tests {
    use super::super::test_support::facts;
    use super::{classify_semantic_seed, extract_semantic_render_input};
    use zen_agent_domain::{
        FrontierFactSection, FrontierFactSeed, FrontierFactSourceKind, SemanticFactClassification,
        SemanticFoldFallbackReason, SemanticFoldPolicy, SourceSequenceRange,
    };

    #[test]
    fn extractor_classifies_sorts_and_bounds_selected_facts() {
        let mut seeds = facts();
        seeds.reverse();
        seeds.push(FrontierFactSeed {
            section: FrontierFactSection::RemainingWork,
            stable_key: "shareable.remaining.outside".into(),
            value: "outside".into(),
            source_range: SourceSequenceRange::new(9, 9).unwrap(),
            source_kind: FrontierFactSourceKind::AssistantMessage,
        });
        let input = extract_semantic_render_input(
            SourceSequenceRange::new(1, 2).unwrap(),
            &seeds,
            &SemanticFoldPolicy::v0192_canary(),
        )
        .unwrap();
        assert_eq!(input.goal.unwrap().stable_key, "shareable.goal.primary");
        assert_eq!(input.decisions.len(), 1);
        assert!(input.remaining_work.is_empty());
        assert_eq!(
            classify_semantic_seed(&seeds[0]),
            SemanticFactClassification::Shareable
        );
    }

    #[test]
    fn any_unsafe_selected_seed_denies_the_complete_input() {
        let mut seeds = facts();
        seeds.push(FrontierFactSeed {
            section: FrontierFactSection::MaterialToolOutcomes,
            stable_key: "shareable.outcomes.raw".into(),
            value: "{\"authorization\":\"Bearer poison\"}".into(),
            source_range: SourceSequenceRange::new(2, 2).unwrap(),
            source_kind: FrontierFactSourceKind::RawToolPayload,
        });
        assert_eq!(
            extract_semantic_render_input(
                SourceSequenceRange::new(1, 2).unwrap(),
                &seeds,
                &SemanticFoldPolicy::v0192_canary(),
            ),
            Err(SemanticFoldFallbackReason::ClassificationDenied)
        );
    }

    #[test]
    fn canonical_typed_runtime_projection_is_shareable_but_untrusted_json_is_not() {
        let mut trusted = facts()[0].clone();
        trusted.value = r#"{"to_state":"completed"}"#.into();
        trusted.source_kind = FrontierFactSourceKind::RuntimeEventProjection;
        assert_eq!(
            classify_semantic_seed(&trusted),
            SemanticFactClassification::Shareable
        );
        trusted.source_kind = FrontierFactSourceKind::AssistantMessage;
        assert_eq!(
            classify_semantic_seed(&trusted),
            SemanticFactClassification::Unknown
        );
    }

    #[test]
    fn duplicate_resolution_and_utf8_truncation_are_deterministic() {
        let mut seeds = facts();
        seeds.push(FrontierFactSeed {
            section: FrontierFactSection::Decisions,
            stable_key: "shareable.decisions.route".into(),
            value: "较新的决定".repeat(100),
            source_range: SourceSequenceRange::new(2, 2).unwrap(),
            source_kind: FrontierFactSourceKind::AssistantMessage,
        });
        let input = extract_semantic_render_input(
            SourceSequenceRange::new(1, 2).unwrap(),
            &seeds,
            &SemanticFoldPolicy::v0192_canary(),
        )
        .unwrap();
        assert_eq!(input.decisions.len(), 1);
        assert!(input.decisions[0].value.len() <= 256);
        assert!(std::str::from_utf8(input.decisions[0].value.as_bytes()).is_ok());
    }
}
