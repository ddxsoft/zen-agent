//! A fixed-endpoint OAuth client. No Feishu token escapes this module.
use anyhow::{ensure, Result};
use async_trait::async_trait;
use serde_json::Value;
use std::time::Duration;
use zen_agent_domain::ExternalIdentity;
use zen_agent_ports::IdentityProviderPort;

pub struct FeishuIdentityProvider {
    client: reqwest::Client,
    app_id: String,
    tenant_key: String,
    secret: String,
    redirect: String,
    token_url: String,
    user_url: String,
}
impl FeishuIdentityProvider {
    pub fn new(app_id: &str, tenant_key: &str, secret: &str, redirect: &str) -> Result<Self> {
        ExternalIdentity::feishu(app_id, tenant_key, "validation")?;
        let url = url::Url::parse(redirect)
            .map_err(|_| anyhow::anyhow!("team.oauth.configuration_invalid"))?;
        ensure!(
            url.scheme() == "https"
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && !secret.is_empty(),
            "team.oauth.configuration_invalid"
        );
        Ok(Self {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(10))
                .connect_timeout(Duration::from_secs(5))
                .build()?,
            app_id: app_id.into(),
            tenant_key: tenant_key.into(),
            secret: secret.into(),
            redirect: redirect.into(),
            token_url: "https://accounts.feishu.cn/oauth/v3/token".into(),
            user_url: "https://open.feishu.cn/open-apis/authen/v1/user_info".into(),
        })
    }
    #[cfg(feature = "web-test-fixture")]
    pub fn for_fixture(
        app_id: &str,
        tenant_key: &str,
        secret: &str,
        redirect: &str,
        base: &str,
    ) -> Result<Self> {
        let url = url::Url::parse(base)?;
        ensure!(
            url.scheme() == "http"
                && url.host_str().is_some_and(|h| h
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())),
            "fixture must be loopback"
        );
        let mut result = Self::new(app_id, tenant_key, secret, redirect)?;
        result.token_url = format!("{base}/oauth/v3/token");
        result.user_url = format!("{base}/open-apis/authen/v1/user_info");
        Ok(result)
    }
    async fn exchange(&self, code: &str) -> Result<ExternalIdentity> {
        ensure!(!code.is_empty() && code.len() <= 4096, "invalid code");
        let token=read_json(self.client.post(&self.token_url).json(&serde_json::json!({"grant_type":"authorization_code","client_id":self.app_id,"client_secret":self.secret,"code":code,"redirect_uri":self.redirect})).send().await?).await?;
        ensure!(
            token.get("code").and_then(Value::as_i64) == Some(0),
            "token rejected"
        );
        ensure!(
            token.get("token_type").and_then(Value::as_str) == Some("Bearer"),
            "token rejected"
        );
        ensure!(
            token
                .get("expires_in")
                .and_then(Value::as_i64)
                .is_some_and(|n| n > 0),
            "token rejected"
        );
        if let Some(app) = token.get("app_id") {
            ensure!(app.as_str() == Some(&self.app_id), "scope rejected");
        }
        let access = token
            .get("access_token")
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty() && v.len() <= 16384)
            .ok_or_else(|| anyhow::anyhow!("token rejected"))?;
        let user = read_json(
            self.client
                .get(&self.user_url)
                .bearer_auth(access)
                .send()
                .await?,
        )
        .await?;
        ensure!(
            user.get("code").and_then(Value::as_i64) == Some(0),
            "user rejected"
        );
        let data = &user["data"];
        ensure!(
            data.get("tenant_key").and_then(Value::as_str) == Some(&self.tenant_key),
            "scope rejected"
        );
        // user_info is bound to this app by the code exchange; app_id is not normally returned.
        if let Some(app) = data.get("app_id") {
            ensure!(app.as_str() == Some(&self.app_id), "scope rejected");
        }
        ExternalIdentity::feishu(
            &self.app_id,
            &self.tenant_key,
            data.get("open_id")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("identity rejected"))?,
        )
    }
}
async fn read_json(mut response: reqwest::Response) -> Result<Value> {
    ensure!(response.status().is_success(), "upstream rejected");
    ensure!(
        response.content_length().is_none_or(|n| n <= 65536),
        "response too large"
    );
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(body.len() + chunk.len() <= 65536, "response too large");
        body.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(&body)?)
}
#[async_trait]
impl IdentityProviderPort for FeishuIdentityProvider {
    fn authorization_url(&self, state: &str) -> Result<String> {
        ensure!(
            !state.is_empty() && state.len() <= 256,
            "team.oauth.invalid_state"
        );
        let mut url = url::Url::parse("https://accounts.feishu.cn/open-apis/authen/v1/authorize")?;
        url.query_pairs_mut().extend_pairs([
            ("client_id", self.app_id.as_str()),
            ("response_type", "code"),
            ("redirect_uri", self.redirect.as_str()),
            ("state", state),
        ]);
        Ok(url.into())
    }
    async fn exchange_code(&self, code: &str) -> Result<ExternalIdentity> {
        self.exchange(code)
            .await
            .map_err(|_| anyhow::anyhow!("team.oauth.exchange_failed"))
    }
}
