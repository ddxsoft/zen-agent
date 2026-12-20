use std::collections::HashSet;
use std::convert::Infallible;
use std::time::Duration;

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        Path, Query, State,
    },
    http::HeaderMap,
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
};
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zen_agent_adapters::RuntimeEventNotice;

use super::{error::WorkbenchApiError, WorkbenchState};

const EVENTS_SCHEMA_VERSION: &str = "zen.workbench.events/v1";
const DEFAULT_REPLAY_LIMIT: usize = 256;
const MAX_REPLAY_LIMIT: usize = 512;

fn parse_cursor_query(
    params: Vec<(String, String)>,
) -> Result<(Option<i64>, usize), WorkbenchApiError> {
    let mut seen = HashSet::new();
    let mut after_sequence_no = None;
    let mut replay_limit = DEFAULT_REPLAY_LIMIT;
    for (key, value) in params {
        if !matches!(key.as_str(), "after_sequence_no" | "replay_limit")
            || !seen.insert(key.clone())
        {
            return Err(WorkbenchApiError::invalid_input());
        }
        match key.as_str() {
            "after_sequence_no" => {
                let parsed = value
                    .parse::<i64>()
                    .ok()
                    .filter(|value| *value >= 0)
                    .ok_or_else(WorkbenchApiError::invalid_input)?;
                after_sequence_no = Some(parsed);
            }
            "replay_limit" => {
                let parsed = value
                    .parse::<usize>()
                    .map_err(|_| WorkbenchApiError::invalid_input())?;
                replay_limit = parsed.clamp(1, MAX_REPLAY_LIMIT);
            }
            _ => return Err(WorkbenchApiError::invalid_input()),
        }
    }
    Ok((after_sequence_no, replay_limit))
}

fn parse_last_event_id(headers: &HeaderMap) -> Result<Option<i64>, WorkbenchApiError> {
    let values = headers
        .get_all("last-event-id")
        .iter()
        .collect::<Vec<_>>();
    if values.len() > 1 {
        return Err(WorkbenchApiError::invalid_input());
    }
    let Some(value) = values.first() else {
        return Ok(None);
    };
    let raw = value
        .to_str()
        .map_err(|_| WorkbenchApiError::invalid_input())?;
    raw.trim()
        .parse::<i64>()
        .ok()
        .filter(|value| *value >= 0)
        .map(Some)
        .ok_or_else(WorkbenchApiError::invalid_input)
}

fn map_watch_error(error: impl std::fmt::Display) -> WorkbenchApiError {
    let message = error.to_string();
    if message.contains("not found") || message.contains("not_found") {
        WorkbenchApiError::not_found()
    } else {
        tracing::warn!(reason = %message, "workbench event stream lookup failed");
        WorkbenchApiError::unavailable()
    }
}

async fn recv_notice(
    receiver: &mut Option<broadcast::Receiver<RuntimeEventNotice>>,
) -> Result<RuntimeEventNotice, broadcast::error::RecvError> {
    match receiver {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

async fn send_frame(
    tx: &mpsc::Sender<Result<Event, Infallible>>,
    shutdown: &CancellationToken,
    frame: Event,
) -> bool {
    tokio::select! {
        _ = tx.closed() => false,
        _ = shutdown.cancelled() => false,
        result = tx.send(Ok(frame)) => result.is_ok(),
    }
}

pub(crate) async fn stream_session_events(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Response, WorkbenchApiError> {
    if state.shutdown.is_cancelled() {
        return Err(WorkbenchApiError::unavailable());
    }
    let Path(session_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let Query(query) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    let (query_cursor, replay_limit) = parse_cursor_query(query)?;
    let last_event_id = parse_last_event_id(&headers)?;
    if let (Some(header_cursor), Some(query_cursor)) = (last_event_id, query_cursor) {
        if header_cursor != query_cursor {
            return Err(WorkbenchApiError::invalid_input());
        }
    }
    let mut cursor = last_event_id.or(query_cursor).unwrap_or(0);
    let uuid = Uuid::parse_str(&session_id).map_err(|_| WorkbenchApiError::not_found())?;
    let canonical_session_id = uuid.to_string();
    let runner = state.app.session_event_watch_runner();
    let snapshot = runner
        .get_session(canonical_session_id.clone())
        .await
        .map_err(map_watch_error)?
        .ok_or_else(WorkbenchApiError::not_found)?;
    let runtime_event_count = snapshot.runtime_event_count as i64;
    let permit = state
        .sse_permits
        .clone()
        .try_acquire_owned()
        .map_err(|_| WorkbenchApiError::sse_capacity_exceeded())?;
    let shutdown = state.shutdown.clone();
    let mut notice_rx = state
        .event_notifier
        .as_ref()
        .map(|notifier| notifier());
    let (tx, rx) = mpsc::channel::<Result<Event, Infallible>>(64);
    state.tasks.spawn(async move {
        let _permit = permit;
        if cursor > runtime_event_count {
            let envelope = json!({
                "schema_version": EVENTS_SCHEMA_VERSION,
                "session_id": canonical_session_id,
                "cursor": cursor,
                "runtime_event_count": runtime_event_count,
            });
            if let Ok(event) = Event::default()
                .event("WatchCursorOutOfRange")
                .json_data(envelope)
            {
                let _ = send_frame(&tx, &shutdown, event).await;
            }
            return;
        }
        let fallback_period = if notice_rx.is_some() {
            Duration::from_secs(2)
        } else {
            Duration::from_millis(250)
        };
        let mut fallback = tokio::time::interval_at(
            tokio::time::Instant::now() + fallback_period,
            fallback_period,
        );
        fallback.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            if shutdown.is_cancelled() || tx.is_closed() {
                return;
            }
            loop {
                let events = tokio::select! {
                    _ = tx.closed() => return,
                    _ = shutdown.cancelled() => return,
                    result = runner.list_runtime_events_after_bounded(
                        canonical_session_id.clone(),
                        cursor,
                        replay_limit,
                    ) => match result {
                        Ok(events) => events,
                        Err(error) => {
                            tracing::warn!(
                                session_id = %canonical_session_id,
                                error = %error,
                                "workbench event stream read failed"
                            );
                            return;
                        }
                    }
                };
                let fetched = events.len();
                for event in events {
                    if event.sequence_no <= cursor {
                        continue;
                    }
                    cursor = event.sequence_no;
                    let payload = serde_json::from_str::<Value>(&event.payload_json)
                        .unwrap_or_else(|_| Value::String(event.payload_json.clone()));
                    let envelope = json!({
                        "schema_version": EVENTS_SCHEMA_VERSION,
                        "session_id": canonical_session_id,
                        "sequence_no": event.sequence_no,
                        "event_type": event.event_kind,
                        "payload": payload,
                        "recorded_at": event.recorded_at,
                    });
                    let Ok(frame) = Event::default()
                        .id(event.sequence_no.to_string())
                        .event(event.event_kind)
                        .json_data(envelope)
                    else {
                        continue;
                    };
                    if !send_frame(&tx, &shutdown, frame).await {
                        return;
                    }
                }
                if fetched < replay_limit {
                    break;
                }
            }
            loop {
                tokio::select! {
                    _ = tx.closed() => return,
                    _ = shutdown.cancelled() => return,
                    notice = recv_notice(&mut notice_rx) => {
                        match notice {
                            Ok(RuntimeEventNotice::Session(changed)) if changed.0 == uuid => break,
                            Ok(_) => continue,
                            Err(broadcast::error::RecvError::Lagged(_)) => break,
                            Err(broadcast::error::RecvError::Closed) => {
                                notice_rx = None;
                                continue;
                            }
                        }
                    }
                    _ = fallback.tick() => break,
                }
            }
        }
    });
    let stream = futures::stream::unfold(rx, |mut rx| async move {
        let item = rx.recv().await?;
        Some((item, rx))
    });
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::http::Method;
    use serde_json::json;

    use super::super::test_support::{call, fixture, fixture_with_limit, open_sse, SseFrames};

    async fn create_session(router: &axum::Router) -> String {
        let (status, _, body) = call(
            router,
            Method::POST,
            "/api/workbench/v1/sessions",
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 201, "{body}");
        body["session_id"].as_str().unwrap().to_owned()
    }

    async fn wait_for_assistant(router: &axum::Router, session_id: &str) -> u64 {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let (status, _, transcript) = call(
                router,
                Method::GET,
                &format!("/api/workbench/v1/sessions/{session_id}/transcript?limit=200"),
                None,
            )
            .await;
            assert_eq!(status, 200, "{transcript}");
            if transcript["items"].as_array().is_some_and(|items| {
                items.iter().any(|item| {
                    item["role"] == "assistant"
                        && item["text"].as_str().is_some_and(|text| !text.is_empty())
                })
            }) {
                return transcript["runtime_event_count"].as_u64().unwrap();
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "assistant reply did not arrive: {transcript}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    #[tokio::test]
    async fn sse_streams_replayed_and_live_events_with_sequence_id() {
        let (router, _app, _state) = fixture().await;
        let session_id = create_session(&router).await;
        let (status, headers, body) = open_sse(
            &router,
            &format!("/api/workbench/v1/sessions/{session_id}/events"),
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert!(headers["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream"));
        assert_eq!(headers["cache-control"], "no-store");
        let mut frames = SseFrames::new(body);

        let (status, _, accepted) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/turns"),
            Some(&json!({"prompt": "hello sse"})),
        )
        .await;
        assert_eq!(status, 202, "{accepted}");

        let mut events = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            let frame = tokio::time::timeout(remaining, frames.next_frame())
                .await
                .expect("sse frame timeout")
                .expect("sse frame");
            let id: u64 = frame.id.as_deref().expect("id").parse().unwrap();
            let event = frame.event.as_deref().expect("event").to_owned();
            assert_eq!(frame.data["sequence_no"].as_u64(), Some(id));
            assert_eq!(frame.data["event_type"], event.as_str());
            assert_eq!(frame.data["session_id"], session_id.as_str());
            events.push((id, event));
            if events.iter().any(|(_, event)| event == "AssistantTurnCompleted") {
                break;
            }
        }
        let ids: Vec<u64> = events.iter().map(|(id, _)| *id).collect();
        assert!(ids.windows(2).all(|window| window[0] < window[1]), "{ids:?}");
        assert_eq!(ids.first(), Some(&1));
    }

    #[tokio::test]
    async fn sse_resumes_cleanly_from_last_event_id_header() {
        let (router, _app, _state) = fixture().await;
        let session_id = create_session(&router).await;
        let (status, _, accepted) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/turns"),
            Some(&json!({"prompt": "hello resume"})),
        )
        .await;
        assert_eq!(status, 202, "{accepted}");
        let total = wait_for_assistant(&router, &session_id).await;

        let (status, _, body) = open_sse(
            &router,
            &format!("/api/workbench/v1/sessions/{session_id}/events"),
            Some("2"),
        )
        .await;
        assert_eq!(status, 200);
        let mut frames = SseFrames::new(body);
        let mut replay = Vec::new();
        while let Ok(Some(frame)) = tokio::time::timeout(Duration::from_millis(500), frames.next_frame()).await {
            let id: u64 = frame.id.unwrap().parse().unwrap();
            replay.push(id);
            if id >= total {
                break;
            }
        }
        let expected: Vec<u64> = (3..=total).collect();
        assert_eq!(replay, expected, "resume must replay without gaps or duplicates");
        assert!(replay.windows(2).all(|window| window[0] < window[1]));

        let request = {
            let mut req = super::super::test_support::authorized_request(
                Method::GET,
                &format!("/api/workbench/v1/sessions/{session_id}/events?after_sequence_no=1"),
                None,
            );
            req.headers_mut().insert("last-event-id", "9".parse().unwrap());
            req
        };
        let response = tower::ServiceExt::oneshot(router.clone(), request)
            .await
            .unwrap();
        assert_eq!(response.status(), 400);
        let bytes = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["error"], "workbench.invalid_input");
    }

    #[tokio::test]
    async fn sse_emits_cursor_out_of_range_terminal_event() {
        let (router, _app, _state) = fixture().await;
        let session_id = create_session(&router).await;
        let (status, _, body) = open_sse(
            &router,
            &format!(
                "/api/workbench/v1/sessions/{session_id}/events?after_sequence_no=9999"
            ),
            None,
        )
        .await;
        assert_eq!(status, 200);
        let mut frames = SseFrames::new(body);
        let frame = tokio::time::timeout(Duration::from_secs(2), frames.next_frame())
            .await
            .expect("terminal frame timeout")
            .expect("terminal frame");
        assert_eq!(frame.event.as_deref(), Some("WatchCursorOutOfRange"));
        assert_eq!(frame.data["cursor"], 9999);
        assert_eq!(frame.data["runtime_event_count"], 1);
        assert!(tokio::time::timeout(Duration::from_secs(2), frames.next_frame())
            .await
            .expect("stream end timeout")
            .is_none());
    }

    #[tokio::test]
    async fn sse_enforces_max_sse_connections_with_429() {
        let (router, _app, _state) = fixture_with_limit(1).await;
        let session_id = create_session(&router).await;
        let path = format!("/api/workbench/v1/sessions/{session_id}/events");
        let (status, _, first_body) = open_sse(&router, &path, None).await;
        assert_eq!(status, 200);
        let (status, _, body) = call(&router, Method::GET, &path, None).await;
        assert_eq!(status, 429, "{body}");
        assert_eq!(body["error"], "workbench.sse_capacity_exceeded");
        drop(first_body);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            let (status, _, body) = open_sse(&router, &path, None).await;
            if status == 200 {
                drop(body);
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "permit was not released after disconnect: {status}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    #[tokio::test]
    async fn sse_closes_cleanly_on_shutdown_token() {
        let (router, _app, state) = fixture().await;
        let session_id = create_session(&router).await;
        let (status, _, body) = open_sse(
            &router,
            &format!("/api/workbench/v1/sessions/{session_id}/events"),
            None,
        )
        .await;
        assert_eq!(status, 200);
        let mut frames = SseFrames::new(body);
        let _first = tokio::time::timeout(Duration::from_secs(2), frames.next_frame())
            .await
            .expect("first frame timeout")
            .expect("first frame");
        state.shutdown_token().cancel();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(!remaining.is_zero(), "sse stream did not close on shutdown");
            match tokio::time::timeout(remaining, frames.next_frame()).await {
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => panic!("sse stream did not close on shutdown"),
            }
        }
    }
}
