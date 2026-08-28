use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use zen_agent_domain::{
    ReplayInvocationLoadContext, ReplayLoadChargeError, ReplayLoadState, ReplayLoadTarget,
    SourceSequenceRange,
};
use zen_agent_ports::{RuntimeEventReplayMetadata, RuntimeEventStorePort};

use crate::session::context_planning::estimator::{
    CharFallbackContextUnitEstimator, ContextUnitEstimator,
};

use super::replay_loader_contract::{
    ReplayLoadStopReason, ReplaySequenceGap, ReplayWindowLoadOutput, ReplayWindowLoadRequest,
    ReplayWindowLoader,
};

pub struct StoreReplayWindowLoader<'a> {
    store: &'a dyn RuntimeEventStorePort,
}

impl<'a> StoreReplayWindowLoader<'a> {
    pub fn new(store: &'a dyn RuntimeEventStorePort) -> Self {
        Self { store }
    }
}

#[async_trait]
impl ReplayWindowLoader for StoreReplayWindowLoader<'_> {
    async fn load_window(
        &self,
        invocation: &mut ReplayInvocationLoadContext,
        request: ReplayWindowLoadRequest,
    ) -> Result<ReplayWindowLoadOutput> {
        request.validate(invocation)?;
        let snapshot = invocation.snapshot();
        let target = match snapshot.target() {
            ReplayLoadTarget::Empty => {
                return ReplayWindowLoadOutput::new(
                    Vec::new(),
                    None,
                    None,
                    false,
                    None,
                    ReplayLoadState::CaughtUp,
                    false,
                    false,
                    &request,
                    snapshot,
                );
            }
            ReplayLoadTarget::Through(target) => target,
        };
        if request.resume_after.is_some_and(|cursor| cursor >= target) {
            return ReplayWindowLoadOutput::new(
                Vec::new(),
                None,
                None,
                false,
                None,
                ReplayLoadState::CaughtUp,
                false,
                false,
                &request,
                snapshot,
            );
        }

        let mut cursor = request.resume_after;
        let mut selected = Vec::<RuntimeEventReplayMetadata>::new();
        let mut gap = None;
        let mut stop_reason = None;

        loop {
            if cursor.is_some_and(|value| value >= target) {
                break;
            }
            if invocation.ledger().remaining_events() == 0 {
                stop_reason = Some(ReplayLoadStopReason::ReplayLoadBudgetExhausted(
                    ReplayLoadChargeError::EventLimit,
                ));
                break;
            }
            if invocation.ledger().remaining_pages() == 0 {
                stop_reason = Some(ReplayLoadStopReason::ReplayLoadBudgetExhausted(
                    ReplayLoadChargeError::PageLimit,
                ));
                break;
            }

            let page_limit = request
                .metadata_page_limit
                .min(invocation.ledger().remaining_events());
            invocation.charge_metadata_page()?;
            let page = self
                .store
                .list_session_event_replay_metadata_page(
                    &request.session_id,
                    cursor,
                    target,
                    page_limit,
                )
                .await?;
            if page.len() > page_limit {
                bail!("replay metadata page exceeded requested limit");
            }
            if page.is_empty() {
                bail!("replay metadata ended before frozen target");
            }

            let page_len = page.len();
            for metadata in page {
                let expected_next = match cursor {
                    Some(value) => value
                        .checked_add(1)
                        .ok_or_else(|| anyhow!("replay cursor overflow"))?,
                    None => 1,
                };
                if metadata.sequence_no != expected_next {
                    if metadata.sequence_no > expected_next {
                        gap = Some(ReplaySequenceGap::new(expected_next, metadata.sequence_no)?);
                        break;
                    }
                    bail!("replay metadata sequence regressed or duplicated");
                }
                if metadata.sequence_no > target {
                    bail!("replay metadata crossed frozen target");
                }

                let estimated_units = CharFallbackContextUnitEstimator
                    .upper_bound_for_bytes(metadata.payload_utf8_bytes);
                let budget = invocation.snapshot().budget();
                if metadata.payload_utf8_bytes > budget.max_payload_bytes()
                    || estimated_units > budget.max_estimated_units()
                {
                    stop_reason = Some(ReplayLoadStopReason::OversizedReplayEvent {
                        event_id: metadata.event_id,
                        payload_utf8_bytes: metadata.payload_utf8_bytes,
                        estimated_units,
                    });
                    break;
                }
                if let Err(error) =
                    invocation.charge_event(metadata.payload_utf8_bytes, estimated_units)
                {
                    stop_reason = Some(ReplayLoadStopReason::ReplayLoadBudgetExhausted(error));
                    break;
                }
                cursor = Some(metadata.sequence_no);
                selected.push(metadata);
            }

            if gap.is_some() || stop_reason.is_some() || cursor.is_some_and(|value| value >= target)
            {
                break;
            }
            if page_len < page_limit {
                bail!("replay metadata coverage ended before frozen target");
            }
        }

        let durable_events = if selected.is_empty() {
            Vec::new()
        } else {
            let event_ids = selected
                .iter()
                .map(|metadata| metadata.event_id.clone())
                .collect::<Vec<_>>();
            let events = self
                .store
                .materialize_session_events_by_ids(&request.session_id, &event_ids)
                .await?;
            validate_materialization(&request, &selected, &events)?;
            events
        };
        let loaded_range = selected
            .first()
            .zip(selected.last())
            .map(|(first, last)| SourceSequenceRange::new(first.sequence_no, last.sequence_no))
            .transpose()?;
        let state = if gap.is_some() {
            ReplayLoadState::UnrepairableGap
        } else if stop_reason.is_some() {
            ReplayLoadState::Deferred
        } else {
            ReplayLoadState::CaughtUp
        };

        ReplayWindowLoadOutput::new(
            durable_events,
            loaded_range,
            gap,
            state != ReplayLoadState::CaughtUp,
            stop_reason,
            state,
            false,
            false,
            &request,
            snapshot,
        )
    }
}

fn validate_materialization(
    request: &ReplayWindowLoadRequest,
    metadata: &[RuntimeEventReplayMetadata],
    events: &[zen_agent_domain::RuntimeEventRecord],
) -> Result<()> {
    if metadata.len() != events.len() {
        bail!("replay materialization count does not match metadata");
    }
    for (metadata, event) in metadata.iter().zip(events) {
        if event.session_id != request.session_id
            || event.event_id != metadata.event_id
            || event.sequence_no != metadata.sequence_no
            || event.event_kind != metadata.event_kind
            || event.recorded_at != metadata.recorded_at
            || event.payload_json.len() != metadata.payload_utf8_bytes
        {
            bail!("replay materialization does not match metadata");
        }
    }
    Ok(())
}
