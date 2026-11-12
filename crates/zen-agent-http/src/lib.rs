//! Generic authenticated HTTP access over the existing Zen runtime.
mod artifacts;
mod auth;
mod discovery;
mod document_exports;
mod error;
mod json;
mod outputs;
mod sessions;
mod state;
mod tools;
use axum::{
    middleware,
    routing::{get, post},
    Router,
};
pub use state::HttpState;
pub fn router(state: HttpState) -> Router {
    Router::new()
        .route("/api/v1/me", get(discovery::me))
        .route("/api/v1/capabilities", get(discovery::capabilities))
        .route("/api/v1/tool-bindings", get(discovery::bindings))
        .route("/api/v1/tool-calls", post(tools::call))
        .route("/api/v1/tool-results/:id", get(tools::result))
        .route(
            "/api/v1/artifacts",
            post(artifacts::save).get(artifacts::list),
        )
        .route("/api/v1/artifacts/:id", get(artifacts::get))
        .route(
            "/api/v1/sessions",
            post(sessions::create).get(sessions::list),
        )
        .route("/api/v1/sessions/:id", get(sessions::get))
        .route(
            "/api/v1/sessions/:id/messages",
            post(sessions::message).get(sessions::history),
        )
        .route("/api/v1/sessions/:id/turns/:turn", get(sessions::turn))
        .route("/api/v1/sessions/:id/events", get(sessions::events))
        .route(
            "/api/v1/sessions/:id/turns/:turn/cancel",
            post(sessions::cancel),
        )
        .route("/api/v1/sessions/:id/outputs", post(outputs::create))
        .route("/api/v1/outputs", get(outputs::list))
        .route("/api/v1/outputs/:id", get(outputs::get))
        .route("/api/v1/outputs/:id/cancel", post(outputs::cancel))
        .route(
            "/api/v1/outputs/:id/exports",
            post(document_exports::create).get(document_exports::list),
        )
        .route(
            "/api/v1/document-exports/:id",
            get(document_exports::get).delete(document_exports::delete),
        )
        .route(
            "/api/v1/document-exports/:id/cancel",
            post(document_exports::cancel),
        )
        .route(
            "/api/v1/document-exports/:id/file",
            get(document_exports::pdf),
        )
        .route(
            "/api/v1/document-exports/:id/pages/:page",
            get(document_exports::page),
        )
        .fallback(error::not_found)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::authorize,
        ))
        .with_state(state.clone())
        .route(
            "/health/live",
            get(|| async { axum::Json(serde_json::json!({"live":true})) }),
        )
        .route(
            "/health/ready",
            get(move || {
                let state = state.clone();
                async move {
                    let ready = state.is_ready();
                    (
                        if ready {
                            axum::http::StatusCode::OK
                        } else {
                            axum::http::StatusCode::SERVICE_UNAVAILABLE
                        },
                        axum::Json(serde_json::json!({"ready":ready})),
                    )
                }
            }),
        )
}

pub use auth::validate_request_headers;
