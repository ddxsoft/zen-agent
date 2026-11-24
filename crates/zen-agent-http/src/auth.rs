use crate::{error::ApiError, shared::validate_request_headers, state::HttpState};
use axum::{
    extract::{Request, State},
    http::header,
    middleware::Next,
    response::{IntoResponse, Response},
};
use zen_agent_domain::mobile_access::{AccessError, AuthenticatedPrincipal};
async fn principal(
    state: &HttpState,
    headers: &axum::http::HeaderMap,
    uri: &axum::http::Uri,
) -> Result<AuthenticatedPrincipal, ApiError> {
    validate_request_headers(
        headers,
        uri,
        state.access.expected_authority(),
        state.access.public_origin(),
    )?;
    let values = headers
        .get_all(header::AUTHORIZATION)
        .iter()
        .map(|v| {
            v.to_str()
                .map_err(|_| ApiError::new(AccessError::new("invalid_token", 401, false)))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(state.access.authenticate(&values).await?)
}
pub(crate) async fn authorize(
    State(state): State<HttpState>,
    mut r: Request,
    next: Next,
) -> Response {
    let mut response = if !state.is_ready() {
        ApiError::new(AccessError::unavailable()).into_response()
    } else {
        match principal(&state, r.headers(), r.uri()).await {
            Ok(p) => {
                r.extensions_mut().insert(p);
                next.run(r).await
            }
            Err(e) => e.into_response(),
        }
    };
    if response.status().is_client_error() || response.status().is_server_error() {
        if !response
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|v| v == "application/json")
        {
            let status = response.status().as_u16();
            response = ApiError::new(AccessError::new(
                if status == 404 {
                    "not_found"
                } else {
                    "invalid_input"
                },
                status,
                false,
            ))
            .into_response();
        }
    }
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
}
