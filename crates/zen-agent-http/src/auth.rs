use crate::{error::ApiError, state::HttpState};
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

/// Shared Host, URI Authority, Origin, and query-token guard. Proxies must preserve the public Host.
pub fn validate_request_headers(
    headers: &axum::http::HeaderMap,
    uri: &axum::http::Uri,
    expected_authority: &str,
    public_origin: &str,
) -> Result<(), AccessError> {
    let denied = || AccessError::new("request_not_permitted", 403, false);
    let hosts = headers.get_all(header::HOST).iter().collect::<Vec<_>>();
    if hosts.len() != 1
        || !hosts[0]
            .to_str()
            .is_ok_and(|host| host.eq_ignore_ascii_case(expected_authority))
        || uri
            .authority()
            .is_some_and(|authority| !authority.as_str().eq_ignore_ascii_case(expected_authority))
    {
        return Err(denied());
    }
    let origins = headers.get_all(header::ORIGIN).iter().collect::<Vec<_>>();
    if origins.len() > 1
        || origins
            .first()
            .is_some_and(|v| v.to_str().map(|o| o != public_origin).unwrap_or(true))
    {
        return Err(denied());
    }
    if uri.query().is_some_and(|q| {
        url::form_urlencoded::parse(q.as_bytes()).any(|(k, _)| {
            matches!(
                k.to_ascii_lowercase().as_str(),
                "access_token" | "token" | "bearer"
            )
        })
    }) {
        return Err(AccessError::invalid_input());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, Uri};

    #[test]
    fn http_authority_must_agree_with_the_configured_host() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "mobile.fixture:8443".parse().unwrap());
        let expected = "mobile.fixture:8443";
        let origin = "https://mobile.fixture:8443";

        for uri in ["/api/v1/me", "https://MOBILE.fixture:8443/api/v1/me"] {
            assert!(
                validate_request_headers(&headers, &uri.parse().unwrap(), expected, origin).is_ok()
            );
        }
        let other: Uri = "https://other.fixture:8443/api/v1/me".parse().unwrap();
        let denied = validate_request_headers(&headers, &other, expected, origin)
            .expect_err("an Authority inconsistent with the configured Host must be denied");
        assert_eq!(denied.status, 403);
        assert_eq!(denied.code, "request_not_permitted");
    }
}
