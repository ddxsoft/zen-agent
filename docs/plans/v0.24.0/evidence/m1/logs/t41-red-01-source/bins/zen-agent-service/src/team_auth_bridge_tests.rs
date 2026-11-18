use super::*;

#[tokio::test]
async fn v024_t41_bridge_allowlist_authenticates_three_methods_without_user_identity() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect(&format!(
            "sqlite://{}",
            dir.path().join("auth.sqlite").display()
        ))
        .await?,
    );
    let auth = Arc::new(TeamAuthService::new(store.clone(), store, None).await?);
    let key = format!("T41_LAYER_{}", uuid::Uuid::new_v4().simple());
    let first = "t41-layer-original-credential-at-least-32";
    let second = "t41-layer-rotated-credential-at-least-32";
    std::env::set_var(&key, first);
    let ingress = TeamIngress::new(auth, "https://bridge.example", Some(format!("env:{key}")))?
        .with_grpc_authority("127.0.0.1:7777".into());
    for path in [
        BRIDGE,
        "/zenagent.control.v1.ChannelControl/SubmitIngress",
        "/zenagent.control.v1.ChannelControl/SubmitChannelIngress",
    ] {
        let uri = path.parse()?;
        for value in [
            None,
            Some("incorrect-credential-with-at-least-32-bytes"),
            Some(first),
        ] {
            let mut headers = HeaderMap::new();
            if let Some(value) = value {
                headers.insert("x-zen-channel-bridge", value.parse()?);
            }
            let result = ingress.grpc_authorize(&headers, &uri).await;
            if value == Some(first) {
                assert!(
                    result?.is_none(),
                    "bridge transport must not synthesize an actor: {path}"
                );
            } else {
                let status = result.unwrap_err();
                assert_eq!(status.code(), tonic::Code::Unauthenticated);
                assert!(!status.message().contains(first));
            }
        }
        let mut duplicate = HeaderMap::new();
        duplicate.append("x-zen-channel-bridge", first.parse()?);
        duplicate.append("x-zen-channel-bridge", first.parse()?);
        assert_eq!(
            ingress
                .grpc_authorize(&duplicate, &uri)
                .await
                .unwrap_err()
                .code(),
            tonic::Code::Unauthenticated
        );
        std::env::set_var(&key, second);
        let mut headers = HeaderMap::new();
        headers.insert("x-zen-channel-bridge", first.parse()?);
        assert_eq!(
            ingress
                .grpc_authorize(&headers, &uri)
                .await
                .unwrap_err()
                .code(),
            tonic::Code::Unauthenticated
        );
        headers.insert("x-zen-channel-bridge", second.parse()?);
        assert!(ingress.grpc_authorize(&headers, &uri).await?.is_none());
        std::env::set_var(&key, first);
    }
    let mut headers = HeaderMap::new();
    headers.insert("x-zen-channel-bridge", first.parse()?);
    for path in [WHO, "/zenagent.control.v1.ChannelControl/ListChannels"] {
        assert_eq!(
            ingress
                .grpc_authorize(&headers, &path.parse()?)
                .await
                .unwrap_err()
                .code(),
            tonic::Code::Unauthenticated
        );
    }
    std::env::remove_var(key);
    Ok(())
}
