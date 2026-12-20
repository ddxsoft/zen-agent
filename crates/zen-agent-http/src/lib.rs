//! Edition-aware HTTP boundaries over the shared Zen runtime.
//!
//! - `shared`: always-compiled Host/Authority/Origin/query-token security guards.
//! - `team` (`feature = "team-http"`): Team HTTP contract primitives for `zen-team`.
//! - `personal` (`feature = "personal-http"`): Personal Mobile HTTP router for `zen-personal`.

pub mod shared;
pub use shared::validate_request_headers;

#[cfg(feature = "team-http")]
pub mod team;

#[cfg(feature = "personal-http")]
mod artifacts;
#[cfg(feature = "personal-http")]
mod auth;
#[cfg(feature = "personal-http")]
mod discovery;
#[cfg(feature = "personal-http")]
mod document_exports;
#[cfg(feature = "personal-http")]
mod error;
#[cfg(feature = "personal-http")]
mod json;
#[cfg(feature = "personal-http")]
mod outputs;
#[cfg(feature = "personal-http")]
mod sessions;
#[cfg(feature = "personal-http")]
mod skills;
#[cfg(feature = "personal-http")]
mod state;
#[cfg(feature = "personal-http")]
mod tools;
#[cfg(feature = "personal-http")]
pub mod workbench;

#[cfg(feature = "personal-http")]
pub use state::HttpState;

#[cfg(feature = "personal-http")]
pub mod personal {
    pub use crate::{router, HttpState};
}

#[cfg(feature = "personal-http")]
pub fn router(state: HttpState) -> axum::Router {
    use axum::{
        middleware,
        routing::{get, post},
        Router,
    };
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
        .route("/api/v1/skills/catalog", get(skills::catalog))
        .route("/api/v1/skills/usage", get(skills::workspace_usage))
        .route("/api/v1/skills/recommendations", post(skills::recommend))
        .route("/api/v1/sessions/:id/skills", get(skills::session_usage))
        .route("/api/v1/sessions/:id/skills/prepare", post(skills::prepare))
        .route("/api/v1/sessions/:id/skills/confirm", post(skills::confirm))
        .route(
            "/api/v1/sessions/:id/skills/:skill_name",
            axum::routing::delete(skills::detach),
        )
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
