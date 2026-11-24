use anyhow::Result;
use axum::{
    body::{to_bytes, Body},
    Router,
};
use http::{Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;

struct Provider;
#[async_trait::async_trait]
impl zen_agent_ports::IdentityProviderPort for Provider {
    fn authorization_url(&self, _state: &str) -> Result<String> {
        Ok("https://provider.example/".into())
    }
    async fn exchange_code(&self, _code: &str) -> Result<zen_agent_domain::ExternalIdentity> {
        anyhow::bail!("not used by the web entry test")
    }
}

async fn get(
    router: &Router,
    method: &str,
    host: &str,
    path: &str,
) -> Result<http::Response<Body>> {
    Ok(router
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("host", host)
                .body(Body::empty())?,
        )
        .await?)
}

#[tokio::test]
async fn team_web_static_assets_keep_api_private() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}?mode=rwc", temp.path().join("web.db").display());
    let store = Arc::new(zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?);
    let auth = Arc::new(
        zen_agent_app::team_auth::TeamAuthService::new(
            store.clone(),
            store,
            Some(Arc::new(Provider)),
        )
        .await?,
    );
    let router = crate::team_auth::router(crate::team_auth::TeamIngress::new(
        auth,
        "https://zen.example",
        None,
    )?);
    for redirect_path in ["/", "/team"] {
        let response = get(&router, "GET", "zen.example", redirect_path).await?;
        assert_eq!(response.status(), StatusCode::FOUND, "{redirect_path}");
        assert_eq!(response.headers()["location"], "/team/", "{redirect_path}");
        assert_eq!(
            get(&router, "GET", "other.example", redirect_path)
                .await?
                .status(),
            StatusCode::FORBIDDEN,
            "{redirect_path} must reject wrong host"
        );
        assert_eq!(
            get(&router, "POST", "zen.example", redirect_path)
                .await?
                .status(),
            StatusCode::UNAUTHORIZED,
            "POST {redirect_path} must stay private"
        );
    }
    for (path, mime) in [
        ("/team/", "text/html"),
        ("/team/app.js", "text/javascript"),
        ("/team/style.css", "text/css"),
    ] {
        let response = get(&router, "GET", "zen.example", path).await?;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert!(response.headers()["content-type"]
            .to_str()?
            .starts_with(mime));
        assert_eq!(response.headers()["cache-control"], "no-store");
        let csp = response.headers()["content-security-policy"].to_str()?;
        assert!(csp.contains("script-src 'self'") && csp.contains("connect-src 'self'"));
        assert!(!csp.contains("unsafe-inline") && !csp.contains("unsafe-eval"));
        assert!(!to_bytes(response.into_body(), 512 * 1024).await?.is_empty());
    }
    for path in [
        "/api/v1/me",
        "/api/v1/team/users",
        "/team/private",
        "/team/../private",
    ] {
        assert_eq!(
            get(&router, "GET", "zen.example", path).await?.status(),
            StatusCode::UNAUTHORIZED,
            "{path}"
        );
    }
    assert_eq!(
        get(&router, "POST", "zen.example", "/team/")
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(&router, "GET", "other.example", "/team/")
            .await?
            .status(),
        StatusCode::FORBIDDEN
    );
    let started = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/device/start")
                .header("host", "zen.example")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"device_kind":"web","label":"团队工作台"}"#))?,
        )
        .await?;
    assert_eq!(
        started.status(),
        StatusCode::OK,
        "web must be a recognized device kind"
    );
    Ok(())
}

#[test]
fn team_web_assets_stay_csp_safe_and_cookie_authenticated() {
    let app_js = include_str!("../assets/team/app.js");
    assert!(
        !app_js.contains("!token"),
        "app.js must not reference removed top-level `token` variable"
    );
    for forbidden in [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "eval(",
        "http://",
        "https://",
    ] {
        assert!(
            !app_js.contains(forbidden),
            "app.js must remain CSP/XSS clean without `{forbidden}`"
        );
    }
    for required in [
        "/api/v1/sessions",
        "/api/v1/approvals/pending",
        "/prompts",
        "/decide",
        "/artifacts/",
        "/auth/pairing/redeem",
        "X-Zen-Requested-With",
        "same-origin",
        "/pairing-codes",
    ] {
        assert!(
            app_js.contains(required),
            "app.js missing required endpoint or cookie-auth marker `{required}`"
        );
    }
    assert!(
        !app_js.contains("Bearer ${token}"),
        "app.js must rely on HttpOnly cookies instead of JS-held bearer tokens"
    );
    let index_html = include_str!("../assets/team/index.html");
    assert!(index_html.contains("TEAM / v0.25"));
    assert!(index_html.contains("id=\"pairing-code\""));
}
