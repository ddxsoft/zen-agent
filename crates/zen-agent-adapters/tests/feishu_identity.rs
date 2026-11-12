use anyhow::Result;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use zen_agent_adapters::team_iam::feishu::FeishuIdentityProvider;
use zen_agent_ports::IdentityProviderPort;

#[tokio::test]
async fn oauth_protocol_scope_and_redaction() -> Result<()> {
    for scenario in ["ok", "tenant", "app", "redirect", "error", "oversize"] {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", listener.local_addr()?);
        let server = tokio::spawn(async move {
            for index in 0..if ["redirect", "error", "oversize"].contains(&scenario) {
                1
            } else {
                2
            } {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = vec![0; 8192];
                let n = socket.read(&mut request).await.unwrap();
                let request = String::from_utf8_lossy(&request[..n]);
                if index == 0 {
                    assert!(request.contains("POST /oauth/v3/token"));
                    assert!(request.contains("cli_fixture"));
                    assert!(request.contains("https://zen.example/auth/feishu/callback"));
                    assert!(request.contains("authorization_code"));
                } else {
                    assert!(request.contains("GET /open-apis/authen/v1/user_info"));
                    assert!(request
                        .to_lowercase()
                        .contains("authorization: bearer secret-uat"));
                }
                let body = if index == 0 {
                    if scenario == "error" {
                        r#"{"code":20002,"error_description":"secret-app secret-code secret-uat"}"#
                            .to_owned()
                    } else if scenario == "oversize" {
                        "x".repeat(70000)
                    } else {
                        r#"{"code":0,"access_token":"secret-uat","token_type":"Bearer","expires_in":7200}"#.to_owned()
                    }
                } else {
                    serde_json::json!({"code":0,"data":{"open_id":"ou_a","tenant_key":if scenario=="tenant" {"wrong"} else {"tenant"},"app_id":if scenario=="app" {"wrong"} else {"cli_fixture"}}}).to_string()
                };
                let status = if scenario == "redirect" {
                    "302 Found\r\nLocation: https://attacker.invalid"
                } else {
                    "200 OK"
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        });
        let provider = FeishuIdentityProvider::for_fixture(
            "cli_fixture",
            "tenant",
            "secret-app",
            "https://zen.example/auth/feishu/callback",
            &base,
        )?;
        let url = provider.authorization_url("state")?;
        assert!(url.starts_with("https://accounts.feishu.cn/open-apis/authen/v1/authorize?"));
        assert!(url.contains("client_id=cli_fixture"));
        let result = provider.exchange_code("secret-code").await;
        if scenario == "ok" {
            assert_eq!(
                result?.external_user_id(),
                r#"["cli_fixture","tenant","ou_a"]"#
            );
        } else {
            let message = result.unwrap_err().to_string();
            for secret in [
                "secret-app",
                "secret-code",
                "secret-uat",
                "attacker.invalid",
            ] {
                assert!(!message.contains(secret));
            }
        }
        server.await?;
    }
    Ok(())
}
