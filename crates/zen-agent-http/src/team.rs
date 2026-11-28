//! Team HTTP contract primitives for `zen-team` (Web + future team mobile clients).

use axum::{
    http::{header, HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub use crate::shared::validate_request_headers;

/// Cookie storing the short-lived Feishu login challenge nonce.
pub const TEAM_LOGIN_COOKIE: &str = "__Host-zen-login";
/// Cookie storing the authenticated Team Web `HttpOnly` session token.
pub const TEAM_SESSION_COOKIE: &str = "zen_team_session";
/// Custom CSRF request header required for cookie-authenticated mutations.
pub const TEAM_WEB_CSRF_HEADER: &str = "x-zen-requested-with";

/// Standardized JSON error envelope for Team HTTP endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TeamApiError {
    #[serde(skip_serializing)]
    pub status: StatusCode,
    pub error: Cow<'static, str>,
    pub message: String,
    pub retryable: bool,
}

impl TeamApiError {
    pub fn new(
        status: StatusCode,
        error: impl Into<Cow<'static, str>>,
        message: impl Into<String>,
        retryable: bool,
    ) -> Self {
        Self {
            status,
            error: error.into(),
            message: message.into(),
            retryable,
        }
    }

    /// Builds a standardized error envelope from a status code and machine-readable code.
    pub fn from_code(status: StatusCode, error: impl Into<Cow<'static, str>>) -> Self {
        let error = error.into();
        let message = error.as_ref().to_owned();
        let retryable = matches!(
            status,
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
        );
        Self {
            status,
            error,
            message,
            retryable,
        }
    }
}

impl IntoResponse for TeamApiError {
    fn into_response(self) -> Response {
        let mut response = (self.status, Json(&self)).into_response();
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
        response
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamRateLimitBucket {
    PairingRedeem,
    DeviceAuth,
    SessionPrompt,
}

#[derive(Debug, Clone, Copy)]
struct BucketPolicy {
    capacity: f64,
    refill_per_sec: f64,
}

impl TeamRateLimitBucket {
    fn policy(self) -> BucketPolicy {
        match self {
            // 10 requests / minute burst 10 per client IP for unauthenticated pairing redeem.
            Self::PairingRedeem => BucketPolicy {
                capacity: 10.0,
                refill_per_sec: 10.0 / 60.0,
            },
            // 20 requests / minute burst 20 per client IP for device auth start/poll/confirm.
            Self::DeviceAuth => BucketPolicy {
                capacity: 20.0,
                refill_per_sec: 20.0 / 60.0,
            },
            // 60 requests / minute burst 20 per client for prompt submissions.
            Self::SessionPrompt => BucketPolicy {
                capacity: 20.0,
                refill_per_sec: 60.0 / 60.0,
            },
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Self::PairingRedeem => "pairing",
            Self::DeviceAuth => "device",
            Self::SessionPrompt => "prompt",
        }
    }
}

#[derive(Debug, Clone)]
struct TokenBucketState {
    tokens: f64,
    last_refill: Instant,
}

const MAX_TRACKED_KEYS: usize = 4096;

/// Bounded in-memory token-bucket rate limiter protecting Team HTTP auth & prompt routes.
#[derive(Debug, Clone, Default)]
pub struct TeamRateLimiter {
    buckets: Arc<Mutex<HashMap<String, TokenBucketState>>>,
}

impl TeamRateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Classifies whether an incoming Team HTTP request is subject to rate limiting.
    pub fn classify(method: &Method, path: &str) -> Option<TeamRateLimitBucket> {
        if *method == Method::POST && path == "/auth/pairing/redeem" {
            return Some(TeamRateLimitBucket::PairingRedeem);
        }
        if matches!(
            path,
            "/auth/device/start" | "/auth/device/poll" | "/auth/device"
        ) && (*method == Method::POST || *method == Method::GET)
        {
            return Some(TeamRateLimitBucket::DeviceAuth);
        }
        if *method == Method::POST
            && path.starts_with("/api/v1/sessions/")
            && path.ends_with("/prompts")
        {
            return Some(TeamRateLimitBucket::SessionPrompt);
        }
        None
    }

    /// Extracts client identifier from trusted reverse-proxy headers (loopback fallback).
    ///
    /// Prefers `X-Real-IP` set by the edge proxy; when falling back to `X-Forwarded-For`,
    /// uses the rightmost hop appended by the trusted single-hop proxy so clients cannot
    /// spoof the leftmost entry to bypass rate limits.
    pub fn client_key(headers: &HeaderMap) -> String {
        if let Some(ip) = headers
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|v| !v.is_empty() && v.len() <= 128)
        {
            return ip.to_owned();
        }
        if let Some(last) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| {
                v.split(',')
                    .rev()
                    .map(str::trim)
                    .find(|part| !part.is_empty() && part.len() <= 128)
            })
        {
            return last.to_owned();
        }
        "loopback".to_owned()
    }

    /// Attempts to consume 1 token for `(bucket, client_key)`. Returns `Err(retry_after_secs)`
    /// when rate-limited.
    pub fn check(&self, bucket: TeamRateLimitBucket, client_key: &str) -> Result<(), u64> {
        self.check_at(bucket, client_key, Instant::now())
    }

    pub fn check_at(
        &self,
        bucket: TeamRateLimitBucket,
        client_key: &str,
        now: Instant,
    ) -> Result<(), u64> {
        let policy = bucket.policy();
        let map_key = format!("{}:{client_key}", bucket.tag());
        let mut guard = self
            .buckets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.len() >= MAX_TRACKED_KEYS && !guard.contains_key(&map_key) {
            // Evict idle buckets older than 5 minutes to prevent unbounded memory growth.
            guard.retain(|_, state| {
                now.saturating_duration_since(state.last_refill).as_secs() < 300
            });
            // Never clear all buckets (which would let a flood reset active throttles);
            // evict the oldest non-exhausted bucket first, falling back to oldest overall.
            while guard.len() >= MAX_TRACKED_KEYS {
                let victim = guard
                    .iter()
                    .filter(|(_, state)| state.tokens >= 1.0)
                    .min_by(|(k1, s1), (k2, s2)| {
                        s1.last_refill.cmp(&s2.last_refill).then_with(|| k1.cmp(k2))
                    })
                    .or_else(|| {
                        guard.iter().min_by(|(k1, s1), (k2, s2)| {
                            s1.last_refill.cmp(&s2.last_refill).then_with(|| k1.cmp(k2))
                        })
                    })
                    .map(|(k, _)| k.clone());
                if let Some(key) = victim {
                    guard.remove(&key);
                } else {
                    break;
                }
            }
        }
        let entry = guard.entry(map_key).or_insert(TokenBucketState {
            tokens: policy.capacity,
            last_refill: now,
        });
        let elapsed = now
            .saturating_duration_since(entry.last_refill)
            .as_secs_f64();
        entry.tokens = (entry.tokens + elapsed * policy.refill_per_sec).min(policy.capacity);
        entry.last_refill = now;
        if entry.tokens >= 1.0 {
            entry.tokens -= 1.0;
            Ok(())
        } else {
            let deficit = 1.0 - entry.tokens;
            let retry_after = (deficit / policy.refill_per_sec).ceil().max(1.0) as u64;
            Err(retry_after)
        }
    }

    /// Formats a standardized HTTP `429 Too Many Requests` response with `Retry-After`.
    pub fn too_many_requests_response(retry_after_secs: u64) -> Response {
        let mut response = TeamApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "team.rate_limited",
            "too many requests; retry later",
            true,
        )
        .into_response();
        response.headers_mut().insert(
            header::RETRY_AFTER,
            retry_after_secs.to_string().parse().unwrap(),
        );
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use std::time::Duration;

    #[tokio::test]
    async fn team_api_error_emits_no_store_json_contract() {
        let response = TeamApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "session.container_capacity",
            "container pool is full",
            true,
        )
        .into_response();
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["error"], "session.container_capacity");
        assert_eq!(json["message"], "container pool is full");
        assert_eq!(json["retryable"], true);
    }

    #[tokio::test]
    async fn rate_limiter_enforces_burst_isolates_clients_and_emits_429() {
        let limiter = TeamRateLimiter::new();
        let start = Instant::now();
        for _ in 0..10 {
            assert!(limiter
                .check_at(TeamRateLimitBucket::PairingRedeem, "203.0.113.10", start)
                .is_ok());
        }
        let retry_after = limiter
            .check_at(TeamRateLimitBucket::PairingRedeem, "203.0.113.10", start)
            .expect_err("11th pairing attempt in burst must be rate-limited");
        assert!(retry_after >= 1);

        // Separate client IP has an independent bucket.
        assert!(limiter
            .check_at(TeamRateLimitBucket::PairingRedeem, "203.0.113.11", start)
            .is_ok());

        // After refill window, blocked client recovers cleanly.
        assert!(limiter
            .check_at(
                TeamRateLimitBucket::PairingRedeem,
                "203.0.113.10",
                start + Duration::from_secs(7),
            )
            .is_ok());

        let resp = TeamRateLimiter::too_many_requests_response(retry_after);
        assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(
            resp.headers().get(header::RETRY_AFTER).unwrap(),
            &retry_after.to_string()
        );
        let body = to_bytes(resp.into_body(), 1024).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["error"], "team.rate_limited");
        assert_eq!(json["retryable"], true);
    }

    #[test]
    fn rate_limiter_uses_rightmost_xff_and_never_clears_exhausted_buckets_on_flood() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            "198.51.100.99, 203.0.113.42".parse().unwrap(),
        );
        assert_eq!(TeamRateLimiter::client_key(&headers), "203.0.113.42");
        headers.insert("x-real-ip", "192.0.2.7".parse().unwrap());
        assert_eq!(TeamRateLimiter::client_key(&headers), "192.0.2.7");

        let limiter = TeamRateLimiter::new();
        let start = Instant::now();
        for _ in 0..10 {
            assert!(limiter
                .check_at(TeamRateLimitBucket::PairingRedeem, "attacker", start)
                .is_ok());
        }
        assert!(limiter
            .check_at(TeamRateLimitBucket::PairingRedeem, "attacker", start)
            .is_err());

        // Flood beyond MAX_TRACKED_KEYS distinct IPs: table stays bounded and attacker stays blocked.
        for i in 0..(MAX_TRACKED_KEYS + 32) {
            let key = format!("flood-{i}");
            let _ = limiter.check_at(
                TeamRateLimitBucket::PairingRedeem,
                &key,
                start + Duration::from_millis(1),
            );
        }
        assert!(
            limiter
                .check_at(
                    TeamRateLimitBucket::PairingRedeem,
                    "attacker",
                    start + Duration::from_millis(2),
                )
                .is_err(),
            "key-table eviction must never reset an actively throttled client"
        );
        assert!(limiter.buckets.lock().unwrap().len() <= MAX_TRACKED_KEYS);
    }
}
