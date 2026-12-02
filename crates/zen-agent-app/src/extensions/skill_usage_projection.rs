use super::{skill_admission::SkillAdmissionPosture, skill_usage::*};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(crate) const MAX_USAGE_RESPONSE_BYTES: usize = 128 * 1024;

impl From<SkillAdmissionPosture> for SkillUsageAdmission {
    fn from(value: SkillAdmissionPosture) -> Self {
        match value {
            SkillAdmissionPosture::Ready => Self::Ready,
            SkillAdmissionPosture::Warn => Self::Warn,
            SkillAdmissionPosture::Disabled => Self::Disabled,
            SkillAdmissionPosture::Blocked => Self::Blocked,
            SkillAdmissionPosture::Setup => Self::SetupRequired,
            SkillAdmissionPosture::Fallback => Self::Fallback,
            SkillAdmissionPosture::Unavailable => Self::Unavailable,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SkillUsageTurnEvidence {
    pub default_state: SkillUsageLastTurn,
    pub turn_id: Option<String>,
    pub through_sequence_no: Option<i64>,
    pub items: BTreeMap<String, SkillUsageTurnItem>,
}

#[derive(Debug, Clone)]
pub(crate) struct SkillUsageTurnItem {
    pub state: SkillUsageLastTurn,
    pub reason_codes: Vec<String>,
    pub source: Option<SkillUsageSourceKind>,
    pub version_id: Option<String>,
}

impl SkillUsageTurnEvidence {
    pub(crate) fn unavailable() -> Self {
        Self {
            default_state: SkillUsageLastTurn::Unavailable,
            turn_id: None,
            through_sequence_no: None,
            items: BTreeMap::new(),
        }
    }
}

pub(crate) fn usage_primary_action(
    item: &SkillUsageItemSnapshot,
    facts_available: bool,
    daily_use_capable: bool,
    has_package: bool,
) -> SkillUsageAction {
    if !facts_available || item.selection == SkillUsageSelection::Unavailable {
        return SkillUsageAction::None;
    }
    if item.selection == SkillUsageSelection::Current {
        return SkillUsageAction::Remove;
    }
    if item.selection == SkillUsageSelection::Stale {
        return if daily_use_capable
            && has_package
            && matches!(
                item.admission,
                SkillUsageAdmission::Ready | SkillUsageAdmission::Warn
            ) {
            SkillUsageAction::Use
        } else {
            SkillUsageAction::Remove
        };
    }
    if item.sources.iter().any(|source| {
        source.kind == SkillUsageSourceKind::Lifecycle
            && source.scope == SkillUsageSourceScope::Global
            && source.effective
    }) || (!has_package
        && item
            .sources
            .iter()
            .any(|source| source.kind == SkillUsageSourceKind::Lifecycle))
    {
        return SkillUsageAction::ManageLifecycle;
    }
    match item.admission {
        SkillUsageAdmission::Ready | SkillUsageAdmission::Warn if daily_use_capable => {
            SkillUsageAction::Use
        }
        SkillUsageAdmission::Ready | SkillUsageAdmission::Warn => SkillUsageAction::None,
        SkillUsageAdmission::SetupRequired => SkillUsageAction::Setup,
        SkillUsageAdmission::Blocked | SkillUsageAdmission::Disabled => SkillUsageAction::Inspect,
        SkillUsageAdmission::Fallback | SkillUsageAdmission::Unavailable => {
            SkillUsageAction::Refresh
        }
    }
}

pub(crate) fn describe_reason_codes(codes: &[String]) -> Vec<SkillReasonDescriptor> {
    codes
        .iter()
        .map(|code| {
            let severity = if code.contains("blocked")
                || code.contains("unavailable")
                || code.contains("conflict")
                || code.contains("disabled")
                || code.contains("invalid")
                || code.contains("error")
            {
                SkillReasonSeverity::Error
            } else if code.contains("warn")
                || code.contains("setup")
                || code.contains("missing")
                || code.contains("stale")
                || code.contains("expired")
                || code.contains("fallback")
            {
                SkillReasonSeverity::Warning
            } else {
                SkillReasonSeverity::Info
            };
            SkillReasonDescriptor {
                code: code.clone(),
                severity,
                safe_message: zen_agent_domain::skill_safety::sanitize_skill_metadata_text(
                    &code.replace(['.', '_'], " "),
                    256,
                ),
            }
        })
        .collect()
}

pub(crate) fn derive_item_capabilities(item: &SkillUsageItemSnapshot) -> SkillActionCapabilities {
    let blocked_summary_code = if matches!(
        item.admission,
        SkillUsageAdmission::Blocked
            | SkillUsageAdmission::Disabled
            | SkillUsageAdmission::SetupRequired
            | SkillUsageAdmission::Unavailable
    ) {
        item.reason_codes.first().cloned()
    } else {
        None
    };
    SkillActionCapabilities {
        can_use: item.primary_action == SkillUsageAction::Use,
        can_confirm: item.primary_action == SkillUsageAction::Confirm,
        can_remove: item.removal_available,
        can_inspect: true,
        primary_action: item.primary_action,
        blocked_summary_code,
    }
}

pub(crate) fn derive_review_capabilities(
    review: &SkillUseReviewSnapshot,
) -> SkillActionCapabilities {
    let can_confirm = review.outcome == SkillUseOutcome::ConfirmationRequired
        && review.primary_action == SkillUsageAction::Confirm
        && review.proposal_id.as_ref().is_some_and(|id| !id.is_empty());
    let can_remove = review.outcome == SkillUseOutcome::AlreadyAttached;
    let blocked_summary_code = if !can_confirm && !can_remove {
        review.reason_codes.first().cloned()
    } else {
        None
    };
    SkillActionCapabilities {
        can_use: false,
        can_confirm,
        can_remove,
        can_inspect: true,
        primary_action: review.primary_action,
        blocked_summary_code,
    }
}

pub(crate) fn bound_usage_item(item: &mut SkillUsageItemSnapshot) {
    for value in [&mut item.display_name, &mut item.purpose] {
        let (bounded, truncated) = truncate_utf8(value, 1024);
        if truncated {
            let bounded = bounded.to_owned();
            *value = bounded;
            item.omitted_count += 1;
        }
    }
    for values in [
        &mut item.reason_codes,
        &mut item.last_turn_reason_codes,
        &mut item.missing_requirement_names,
    ] {
        item.omitted_count += values.len().saturating_sub(16) as u32;
        values.truncate(16);
        for value in values {
            let (bounded, truncated) = truncate_utf8(value, 1024);
            if truncated {
                let bounded = bounded.to_owned();
                *value = bounded;
                item.omitted_count += 1;
            }
        }
    }
    item.omitted_count += item.sources.len().saturating_sub(16) as u32;
    item.sources.truncate(16);
    // Names/IDs remain exact; invalid source identities are withheld, never truncated into another target.
    let source_count = item.sources.len();
    item.sources.retain(|source| {
        source.stable_name.len() <= 128
            && source.version_id.as_ref().is_none_or(|id| id.len() <= 128)
    });
    item.omitted_count += (source_count - item.sources.len()) as u32;
    item.capabilities = derive_item_capabilities(item);
    item.reasons = describe_reason_codes(&item.reason_codes);
    item.truncated |= item.omitted_count > 0;
}

pub(crate) fn project_usage_turn_evidence(
    latest: &zen_agent_ports::LatestSubmittedSkillTurn,
    root_task_id: &str,
    page: zen_agent_ports::SkillTurnEvidencePage,
) -> SkillUsageTurnEvidence {
    use zen_agent_domain::RuntimeEventKind;
    let mut projected = SkillUsageTurnEvidence {
        default_state: SkillUsageLastTurn::Waiting,
        turn_id: Some(latest.turn_id.clone()),
        through_sequence_no: Some(latest.through_sequence_no),
        items: BTreeMap::new(),
    };
    if page.has_more || page.payload_unavailable {
        projected.default_state = SkillUsageLastTurn::Unavailable;
        return projected;
    }
    let parse = || -> Option<(bool, BTreeMap<String, SkillUsageTurnItem>)> {
        let mut terminal = false;
        let mut items = BTreeMap::new();
        for event in page.events {
            let payload: serde_json::Value = serde_json::from_str(&event.payload_json).ok()?;
            let task_id = payload.get("task_id")?.as_str()?;
            if task_id.is_empty() {
                return None;
            }
            if task_id != root_task_id {
                continue;
            }
            if payload
                .get("turn_id")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|id| !id.is_empty() && id != latest.turn_id)
            {
                return None;
            }
            match event.event_kind {
                RuntimeEventKind::SkillContextAttached | RuntimeEventKind::SkillContextSkipped => {
                    let name = payload.get("skill_name")?.as_str()?;
                    zen_agent_domain::SessionSkillName::new(name)
                        .or_else(|_| {
                            zen_agent_domain::SessionSkillName::from_stored_name(name.to_owned())
                        })
                        .ok()?;
                    let skipped = event.event_kind == RuntimeEventKind::SkillContextSkipped;
                    let reason_codes = if skipped {
                        let reason = payload.get("reason_code")?.as_str()?;
                        if reason.is_empty()
                            || reason.len() > 1024
                            || reason.chars().any(char::is_control)
                        {
                            return None;
                        }
                        vec![reason.to_owned()]
                    } else {
                        vec![]
                    };
                    let source = match payload.get("source").and_then(serde_json::Value::as_str) {
                        Some("session_confirmed") => Some(SkillUsageSourceKind::Session),
                        Some("legacy_explicit") => Some(SkillUsageSourceKind::Legacy),
                        Some("lifecycle") => Some(SkillUsageSourceKind::Lifecycle),
                        _ => None,
                    };
                    let version_id = payload
                        .get("skill_version_id")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned);
                    if version_id.as_ref().is_some_and(|id| id.len() > 128) {
                        return None;
                    }
                    items.insert(
                        name.to_owned(),
                        SkillUsageTurnItem {
                            state: if skipped {
                                SkillUsageLastTurn::Skipped
                            } else {
                                SkillUsageLastTurn::Used
                            },
                            reason_codes,
                            source,
                            version_id,
                        },
                    );
                }
                RuntimeEventKind::AssistantTurnCompleted
                | RuntimeEventKind::AssistantTurnFailed
                | RuntimeEventKind::TurnCancelled => terminal = true,
                _ => return None,
            }
        }
        Some((terminal, items))
    };
    match parse() {
        Some((terminal, items)) => {
            projected.default_state = if terminal {
                SkillUsageLastTurn::NoRecord
            } else {
                SkillUsageLastTurn::Waiting
            };
            projected.items = items;
        }
        None => projected.default_state = SkillUsageLastTurn::Unavailable,
    }
    projected
}

pub(crate) fn truncate_utf8(value: &str, max_bytes: usize) -> (&str, bool) {
    let bounded = zen_agent_domain::skill_safety::truncate_utf8_bytes(value, max_bytes);
    (bounded, bounded.len() < value.len())
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct UsagePageToken {
    version: u32,
    binding: String,
    offset: usize,
    page_size: u32,
}

pub(crate) fn paginate_usage(
    mut snapshot: SessionSkillUsageSnapshot,
    page_size: u32,
    token: Option<&str>,
    catalog_scope: &str,
    through_sequence: Option<i64>,
) -> Result<SessionSkillUsageSnapshot, SkillUsageError> {
    if !(1..=100).contains(&page_size) {
        return Err(invalid_page());
    }
    snapshot
        .items
        .sort_by(|left, right| left.skill_name.cmp(&right.skill_name));
    let mut hasher = Sha256::new();
    hasher.update(
        serde_json::to_vec(&(
            &snapshot.session_id,
            snapshot.revision,
            snapshot.daily_use_ui_enabled,
            snapshot.catalog_available,
            snapshot.selection_available,
            snapshot.sources_available,
            snapshot.evidence_available,
            &snapshot.last_turn_id,
            through_sequence,
            catalog_scope,
        ))
        .map_err(|_| invalid_page())?,
    );
    for item in &snapshot.items {
        hasher.update(serde_json::to_vec(item).map_err(|_| invalid_page())?);
    }
    let binding = format!("sha256:{:x}", hasher.finalize());
    let offset = match token {
        None => 0,
        Some(value) => {
            if value.len() > 1024 {
                return Err(invalid_page());
            }
            let bytes = URL_SAFE_NO_PAD.decode(value).map_err(|_| invalid_page())?;
            let token: UsagePageToken =
                serde_json::from_slice(&bytes).map_err(|_| invalid_page())?;
            if token.version != 1
                || token.binding != binding
                || token.page_size != page_size
                || token.offset > snapshot.items.len()
            {
                return Err(SkillUsageError::new(
                    SkillUsageErrorKind::InvalidArgument,
                    "skill.usage.page_stale",
                ));
            }
            token.offset
        }
    };
    let total = snapshot.items.len();
    let desired = (total - offset).min(page_size as usize);
    // Reserve bounded envelope/token space, then charge each item once. Avoid
    // repeatedly serializing a multi-megabyte candidate page to remove one item.
    let mut response_bytes = 4096usize;
    let mut bounded_items = Vec::new();
    for item in snapshot.items.into_iter().skip(offset).take(desired) {
        let item_bytes = serde_json::to_vec(&item).map_err(|_| invalid_page())?.len() + 1;
        if response_bytes.saturating_add(item_bytes) > MAX_USAGE_RESPONSE_BYTES {
            break;
        }
        response_bytes += item_bytes;
        bounded_items.push(item);
    }
    snapshot.truncated |= bounded_items.len() < desired;
    snapshot.omitted_count += (desired - bounded_items.len()) as u32;
    snapshot.items = bounded_items;
    loop {
        let next = offset + snapshot.items.len();
        snapshot.next_page_token = if next < total {
            Some(
                URL_SAFE_NO_PAD.encode(
                    serde_json::to_vec(&UsagePageToken {
                        version: 1,
                        binding: binding.clone(),
                        offset: next,
                        page_size,
                    })
                    .map_err(|_| invalid_page())?,
                ),
            )
        } else {
            None
        };
        if serde_json::to_vec(&snapshot)
            .map_err(|_| invalid_page())?
            .len()
            <= MAX_USAGE_RESPONSE_BYTES
        {
            break;
        }
        if snapshot.items.pop().is_none() {
            return Err(SkillUsageError::new(
                SkillUsageErrorKind::Unavailable,
                "skill.usage.response_budget_exceeded",
            ));
        }
        snapshot.truncated = true;
        snapshot.omitted_count += 1;
    }
    if desired > 0 && snapshot.items.is_empty() {
        return Err(SkillUsageError::new(
            SkillUsageErrorKind::Unavailable,
            "skill.usage.response_budget_exceeded",
        ));
    }
    Ok(snapshot)
}

fn invalid_page() -> SkillUsageError {
    SkillUsageError::new(
        SkillUsageErrorKind::InvalidArgument,
        "skill.usage.invalid_page",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn usage_incomplete_evidence_never_becomes_no_record() {
        let latest = zen_agent_ports::LatestSubmittedSkillTurn {
            turn_id: "root".into(),
            prompt_sequence_no: 1,
            through_sequence_no: 5000,
        };
        for (has_more, payload_unavailable) in [(true, false), (false, true)] {
            let page = zen_agent_ports::SkillTurnEvidencePage {
                events: vec![],
                has_more,
                payload_unavailable,
                materialized_bytes: 0,
            };
            let projected = project_usage_turn_evidence(&latest, "task", page);
            assert_eq!(projected.default_state, SkillUsageLastTurn::Unavailable);
            assert!(projected.items.is_empty());
            assert_eq!(projected.turn_id.as_deref(), Some("root"));
        }
    }

    #[test]
    fn usage_text_never_splits_a_chinese_character() {
        assert_eq!(truncate_utf8("技能用途", 5), ("技", true));
        assert_eq!(truncate_utf8("技能", 6), ("技能", false));
    }

    #[test]
    fn usage_response_budget_pages_without_truncating_targets_or_looping() {
        let mut items = Vec::new();
        for index in 0..100 {
            let mut item = SkillUsageItemSnapshot {
                skill_name: format!("skill.example-{index:03}"),
                display_name: "技能".repeat(600),
                purpose: "用途".repeat(600),
                admission: SkillUsageAdmission::Ready,
                selection: SkillUsageSelection::None,
                last_turn: SkillUsageLastTurn::NoTurn,
                last_turn_reason_codes: vec![],
                sources: vec![],
                reason_codes: vec!["r".repeat(1025); 17],
                missing_requirement_names: vec!["m".repeat(1025); 17],
                primary_action: SkillUsageAction::Use,
                removal_available: false,
                capabilities: SkillActionCapabilities::default(),
                reasons: vec![],
                truncated: false,
                omitted_count: 0,
            };
            bound_usage_item(&mut item);
            assert!(item.truncated && item.omitted_count > 0);
            assert!(item.purpose.len() <= 1024 && item.reason_codes.len() <= 16);
            items.push(item);
        }
        let snapshot = SessionSkillUsageSnapshot {
            session_id: "session".into(),
            revision: Some(0),
            daily_use_ui_enabled: true,
            catalog_available: true,
            selection_available: true,
            sources_available: true,
            evidence_available: true,
            last_turn_id: None,
            items,
            next_page_token: None,
            generated_at_unix_secs: 0,
            truncated: false,
            omitted_count: 0,
        };
        let mut token = None;
        let mut seen = Vec::new();
        loop {
            let page =
                paginate_usage(snapshot.clone(), 100, token.as_deref(), "scope", None).unwrap();
            assert!(serde_json::to_vec(&page).unwrap().len() <= MAX_USAGE_RESPONSE_BYTES);
            assert!(!page.items.is_empty());
            seen.extend(page.items.iter().map(|item| item.skill_name.clone()));
            token = page.next_page_token;
            if token.is_none() {
                break;
            }
        }
        assert_eq!(seen.len(), 100);
        seen.dedup();
        assert_eq!(seen.len(), 100);
    }
}
