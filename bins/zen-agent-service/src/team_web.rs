//! Embedded same-origin workbench; only these exact GET assets are public.
use crate::team_auth::TeamIngress;
use axum::{
    http::{header, Method},
    routing::get,
    Router,
};

pub(crate) fn is_public_asset(method: &Method, path: &str) -> bool {
    method == Method::GET && matches!(path, "/team/" | "/team/app.js" | "/team/style.css")
}

pub(crate) fn router() -> Router<TeamIngress> {
    Router::new()
        .route(
            "/team/",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                    include_str!("../assets/team/index.html"),
                )
            }),
        )
        .route(
            "/team/app.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("../assets/team/app.js"),
                )
            }),
        )
        .route(
            "/team/style.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    include_str!("../assets/team/style.css"),
                )
            }),
        )
}
