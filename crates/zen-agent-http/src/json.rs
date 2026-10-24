use crate::{error::ApiError, state::HttpState};
use axum::{
    extract::{FromRequest, Request},
    http::header,
};
use futures::StreamExt;
use serde::de::DeserializeOwned;
use zen_agent_domain::mobile_access::{parse_json_strict, AccessError};
pub(crate) struct StrictJson<T>(pub T);
#[axum::async_trait]
impl<T: DeserializeOwned + Send> FromRequest<HttpState> for StrictJson<T> {
    type Rejection = ApiError;
    async fn from_request(r: Request, _: &HttpState) -> Result<Self, Self::Rejection> {
        if !r
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|h| h.to_str().ok())
            .is_some_and(|h| {
                h.split(';')
                    .next()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"))
            })
        {
            return Err(AccessError::new("unsupported_media_type", 415, false).into());
        }
        if r.headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .is_some_and(|n| n > 65536)
        {
            return Err(AccessError::new("request_too_large", 413, false).into());
        }
        let mut data = Vec::new();
        let mut stream = r.into_body().into_data_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| AccessError::invalid_input())?;
            if data.len() + chunk.len() > 65536 {
                return Err(AccessError::new("request_too_large", 413, false).into());
            }
            data.extend_from_slice(&chunk);
        }
        let raw = std::str::from_utf8(&data).map_err(|_| AccessError::invalid_input())?;
        Ok(Self(
            serde_json::from_value(parse_json_strict(raw)?)
                .map_err(|_| AccessError::invalid_input())?,
        ))
    }
}

pub(crate) async fn empty_cancel_body(r: Request) -> Result<(), ApiError> {
    let media = r
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .map(str::to_owned);
    let mut stream = r.into_body().into_data_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| AccessError::invalid_input())?;
        if bytes.len() + chunk.len() > 65536 {
            return Err(AccessError::new("request_too_large", 413, false).into());
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Ok(());
    }
    if !media.as_deref().is_some_and(|h| {
        h.split(';')
            .next()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"))
    }) {
        return Err(AccessError::new("unsupported_media_type", 415, false).into());
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| AccessError::invalid_input())?;
    let value = parse_json_strict(text)?;
    if !value.as_object().is_some_and(|o| o.is_empty()) {
        return Err(AccessError::invalid_input().into());
    }
    Ok(())
}
