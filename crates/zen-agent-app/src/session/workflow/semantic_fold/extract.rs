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
