//! Hardened same-origin static asset router for `[local_workbench].static_dir`.
//!
//! Enforces dual-end loopback, exact `Host` header validation, query-token
//! prohibition, `GET`/`HEAD` only, strict path-segment & symlink/reparse
//! checks, canonical containment, 16 MiB file cap, CSP + security headers,
//! and deterministic SPA fallback.

use std::fs;
use std::io::Read;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use axum::{
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::{header, HeaderName, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
};

use super::{auth, error::WorkbenchApiError, WorkbenchState};

const MAX_STATIC_FILE_BYTES: u64 = 16 * 1024 * 1024;
const STATIC_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; font-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'";

const X_CONTENT_TYPE_OPTIONS: HeaderName = HeaderName::from_static("x-content-type-options");
const X_FRAME_OPTIONS: HeaderName = HeaderName::from_static("x-frame-options");
const REFERRER_POLICY: HeaderName = HeaderName::from_static("referrer-policy");

pub(crate) async fn serve_static(
    State(state): State<WorkbenchState>,
    request: Request,
) -> Response {
    let Some(peer) = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|connect_info| connect_info.0)
    else {
        return apply_static_security_headers(
            WorkbenchApiError::non_loopback_peer().into_response(),
            None,
        );
    };
    if !state.listen_address.ip().is_loopback() || !peer.ip().is_loopback() {
        return apply_static_security_headers(
            WorkbenchApiError::non_loopback_peer().into_response(),
            None,
        );
    }
    if let Err(error) = auth::validate_host(&state, request.headers(), request.uri()) {
        return apply_static_security_headers(error.into_response(), None);
    }
    if auth::query_contains_token(request.uri()) {
        return apply_static_security_headers(
            WorkbenchApiError::query_token_forbidden().into_response(),
            None,
        );
    }
    let is_head = match *request.method() {
        Method::GET => false,
        Method::HEAD => true,
        _ => {
            return apply_static_security_headers(
                WorkbenchApiError::new(
                    StatusCode::METHOD_NOT_ALLOWED,
                    "workbench.method_not_allowed",
                    "static workbench assets only accept GET and HEAD",
                    false,
                )
                .into_response(),
                None,
            );
        }
    };
    let Some(canonical_root) = state.static_dir.as_ref() else {
        return apply_static_security_headers(WorkbenchApiError::not_found().into_response(), None);
    };

    let raw_path = request.uri().path();
    let segments = match parse_and_validate_segments(raw_path) {
        Ok(segments) => segments,
        Err(error) => return apply_static_security_headers(error.into_response(), None),
    };

    if segments
        .first()
        .is_some_and(|seg| seg.eq_ignore_ascii_case("api"))
    {
        return apply_static_security_headers(WorkbenchApiError::not_found().into_response(), None);
    }

    if segments.is_empty() {
        return serve_index_html(canonical_root, is_head);
    }

    match resolve_static_candidate(canonical_root, &segments) {
        ResolveOutcome::File(path) => {
            let is_hashed_asset = segments.first().map(String::as_str) == Some("assets")
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_none_or(|name| !name.eq_ignore_ascii_case("index.html"));
            let cache_control = if is_hashed_asset {
                "public, max-age=31536000, immutable"
            } else {
                "no-store"
            };
            serve_regular_file(canonical_root, &path, cache_control, is_head)
        }
        ResolveOutcome::NotFound => {
            let has_extension = segments
                .last()
                .is_some_and(|seg| seg.contains('.'));
            if has_extension {
                apply_static_security_headers(WorkbenchApiError::not_found().into_response(), None)
            } else {
                serve_index_html(canonical_root, is_head)
            }
        }
        ResolveOutcome::Forbidden => apply_static_security_headers(
            WorkbenchApiError::forbidden("static asset path is forbidden").into_response(),
            None,
        ),
    }
}

enum ResolveOutcome {
    File(PathBuf),
    NotFound,
    Forbidden,
}

fn parse_and_validate_segments(raw_path: &str) -> Result<Vec<String>, WorkbenchApiError> {
    if raw_path.contains('\\')
        || raw_path.contains(':')
        || raw_path.chars().any(|ch| ch.is_control())
    {
        return Err(WorkbenchApiError::forbidden(
            "invalid static asset path syntax",
        ));
    }
    let mut segments = Vec::new();
    for raw_seg in raw_path.split('/') {
        if raw_seg.is_empty() {
            continue;
        }
        let decoded = percent_decode_segment(raw_seg)?;
        if decoded.is_empty()
            || decoded == "."
            || decoded == ".."
            || decoded.starts_with('.')
            || decoded.ends_with('.')
            || decoded.ends_with(' ')
            || decoded.contains('/')
            || decoded.contains('\\')
            || decoded.contains(':')
            || decoded.chars().any(|ch| ch.is_control())
        {
            return Err(WorkbenchApiError::forbidden(
                "forbidden static asset path segment",
            ));
        }
        segments.push(decoded);
    }
    Ok(segments)
}

fn percent_decode_segment(input: &str) -> Result<String, WorkbenchApiError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(WorkbenchApiError::invalid_input());
            }
            let hi = hex_val(bytes[i + 1]).ok_or_else(WorkbenchApiError::invalid_input)?;
            let lo = hex_val(bytes[i + 2]).ok_or_else(WorkbenchApiError::invalid_input)?;
            let byte = (hi << 4) | lo;
            if byte == 0 {
                return Err(WorkbenchApiError::forbidden("NUL byte in static path"));
            }
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| WorkbenchApiError::invalid_input())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn resolve_static_candidate(canonical_root: &Path, segments: &[String]) -> ResolveOutcome {
    let mut cursor = canonical_root.to_path_buf();
    for (idx, seg) in segments.iter().enumerate() {
        cursor.push(seg);
        match fs::symlink_metadata(&cursor) {
            Ok(meta) => {
                if zen_agent_adapters::is_symlink_or_reparse_metadata(&meta) {
                    return ResolveOutcome::Forbidden;
                }
                let is_last = idx + 1 == segments.len();
                if is_last {
                    if meta.is_file() {
                        return ResolveOutcome::File(cursor);
                    }
                    return ResolveOutcome::NotFound;
                } else if !meta.is_dir() {
                    return ResolveOutcome::NotFound;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return ResolveOutcome::NotFound;
            }
            Err(_) => return ResolveOutcome::Forbidden,
        }
    }
    ResolveOutcome::NotFound
}

fn serve_index_html(canonical_root: &Path, is_head: bool) -> Response {
    let index_path = canonical_root.join("index.html");
    serve_regular_file(canonical_root, &index_path, "no-store", is_head)
}

fn serve_regular_file(
    canonical_root: &Path,
    path: &Path,
    cache_control: &'static str,
    is_head: bool,
) -> Response {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return apply_static_security_headers(WorkbenchApiError::not_found().into_response(), None);
    };
    if zen_agent_adapters::is_symlink_or_reparse_metadata(&meta) || !meta.is_file() {
        return apply_static_security_headers(
            WorkbenchApiError::forbidden("static asset is not a regular file").into_response(),
            None,
        );
    }
    let Ok(canonical) = fs::canonicalize(path) else {
        return apply_static_security_headers(WorkbenchApiError::not_found().into_response(), None);
    };
    if !canonical.starts_with(canonical_root) {
        return apply_static_security_headers(
            WorkbenchApiError::forbidden("static asset escapes static_dir").into_response(),
            None,
        );
    }
    if meta.len() > MAX_STATIC_FILE_BYTES {
        return apply_static_security_headers(
            WorkbenchApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "workbench.static_asset_too_large",
                "static asset exceeds 16 MiB limit",
                false,
            )
            .into_response(),
            None,
        );
    }
    let bytes = if is_head {
        Vec::new()
    } else {
        match fs::File::open(&canonical) {
            Ok(file) => {
                let mut buf = Vec::new();
                if file.take(MAX_STATIC_FILE_BYTES + 1).read_to_end(&mut buf).is_err() {
                    return apply_static_security_headers(
                        WorkbenchApiError::not_found().into_response(),
                        None,
                    );
                }
                if buf.len() as u64 > MAX_STATIC_FILE_BYTES {
                    return apply_static_security_headers(
                        WorkbenchApiError::new(
                            StatusCode::PAYLOAD_TOO_LARGE,
                            "workbench.static_asset_too_large",
                            "static asset exceeds 16 MiB limit",
                            false,
                        )
                        .into_response(),
                        None,
                    );
                }
                buf
            }
            Err(_) => {
                return apply_static_security_headers(
                    WorkbenchApiError::not_found().into_response(),
                    None,
                );
            }
        }
    };

    let content_type = mime_for_path(&canonical);
    let content_len = if is_head { meta.len() } else { bytes.len() as u64 };
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if let Ok(len) = HeaderValue::from_str(&content_len.to_string()) {
        headers.insert(header::CONTENT_LENGTH, len);
    }
    apply_static_security_headers(response, Some(cache_control))
}

fn mime_for_path(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("json" | "map") => "application/json; charset=utf-8",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

fn apply_static_security_headers(
    mut response: Response,
    cache_control: Option<&'static str>,
) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(STATIC_CSP),
    );
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control.unwrap_or("no-store")),
    );
    response
}
