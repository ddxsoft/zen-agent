use anyhow::Result;
use serde_json::json;
use std::sync::Arc;
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    CredentialScope, ExternalSourceTrustReadinessState, KnowledgeBackendFailure,
    KnowledgeBackendFailureKind as Kind, KnowledgeReasonCode,
};
use zen_agent_ports::{
    ExternalSourceTrustPolicyStorePort, KnowledgeBackendCheckPort, KnowledgeCheckState,
};
#[path = "support/zenkb_http.rs"]
mod support;
use support::{HttpCase, Response, ResponseGate};
fn kind(error: &anyhow::Error) -> Kind {
    error
        .downcast_ref::<KnowledgeBackendFailure>()
        .expect("typed backend error")
        .kind
}

#[tokio::test]
async fn checker_accepts_compatible_contract_and_visible_collection_without_worker() -> Result<()> {
    let case = HttpCase::start().await?;
    let mut caps = case.capabilities_fixture();
    caps["contract_version"] = json!("1.1");
    caps["new_optional"] = json!(true);
    caps["readiness"]["worker"] =
        json!({"implemented":true,"ready":false,"reason":"worker_unavailable"});
    case.enqueue_capabilities(200, caps);
    let probe = case
        .checker()
        .check_backend(&case.scope(), &case.backend_id())
        .await?;
    assert_eq!(probe.state, KnowledgeCheckState::Ready);
    assert_eq!(case.request_count(), 2);
    assert_eq!(probe.readable_count, 1);
    case.close().await
}

#[tokio::test]
async fn checker_stops_at_wrong_instance_version_or_missing_capability() -> Result<()> {
    for (field, value) in [
        ("instance_id", json!("99999999-9999-4999-8999-999999999999")),
        ("contract_version", json!("2.0")),
        ("contract_version", json!("")),
        ("features", json!({})),
    ] {
        let case = HttpCase::start().await?;
        let mut caps = case.capabilities_fixture();
        caps[field] = value;
        case.enqueue_capabilities(200, caps);
        let probe = case
            .checker()
            .check_backend(&case.scope(), &case.backend_id())
            .await?;
        assert_eq!(probe.state, KnowledgeCheckState::Blocked);
        assert_eq!(case.request_count(), 1);
        case.close().await?;
    }
    Ok(())
}

#[tokio::test]
async fn collections_are_paginated_bounded_and_scope_checked() -> Result<()> {
    let case = HttpCase::start().await?;
    case.enqueue_collections(200, support::collections_page(&[], Some("page-two")));
    case.enqueue_collections(200, support::collections_page(&[support::COLLECTION], None));
    let probe = case
        .checker()
        .check_backend(&case.scope(), &case.backend_id())
        .await?;
    assert_eq!(probe.state, KnowledgeCheckState::Ready);
    assert_eq!(case.request_count(), 3);
    assert!(case.requests()[2].path.contains("cursor=page-two"));
    case.close().await?;
    let case = HttpCase::start().await?;
    case.enqueue_collections(200, support::collections_page(&[], None));
    let probe = case
        .checker()
        .check_backend(&case.scope(), &case.backend_id())
        .await?;
    assert_eq!(probe.state, KnowledgeCheckState::Blocked);
    assert_eq!(probe.reason_code, KnowledgeReasonCode::BackendTrustBlocked);
    case.close().await
}

#[tokio::test]
async fn collection_cursor_cycles_and_excess_items_fail_closed() -> Result<()> {
    for excessive in [false, true] {
        let case = HttpCase::start().await?;
        if excessive {
            let ids = (0..201)
                .map(|i| format!("00000000-0000-4000-8000-{i:012}"))
                .collect::<Vec<_>>();
            case.enqueue_collections(
                200,
                support::collections_page(
                    &ids.iter().map(String::as_str).collect::<Vec<_>>(),
                    None,
                ),
            );
        } else {
            case.enqueue_collections(200, support::collections_page(&[], Some("repeat")));
            case.enqueue_collections(200, support::collections_page(&[], Some("repeat")));
        }
        let error = case
            .transport()
            .collections(case.deadline())
            .await
            .unwrap_err();
        assert!(matches!(
            kind(&error),
            Kind::InvalidResponse | Kind::ResponseLimit
        ));
        assert!(case.request_count() <= 3);
        case.close().await?;
    }
    Ok(())
}

#[tokio::test]
async fn remote_failures_are_typed_and_never_expose_response_content() -> Result<()> {
    for (status, code, expected) in [
        (401, "authentication_required", Kind::Authentication),
        (403, "scope_denied", Kind::ScopeDenied),
        (409, "index_not_ready", Kind::IndexNotReady),
        (429, "capacity_exceeded", Kind::CapacityExceeded),
        (503, "model_unavailable", Kind::ModelUnavailable),
        (503, "backend_unavailable", Kind::BackendUnavailable),
        (504, "deadline_exceeded", Kind::Timeout),
        (401, "scope_denied", Kind::InvalidResponse),
        (500, "backend_unavailable", Kind::InvalidResponse),
    ] {
        let case = HttpCase::start().await?;
        case.enqueue_capabilities(status, support::error(code));
        let error = case
            .transport()
            .capabilities(case.deadline())
            .await
            .unwrap_err();
        assert_eq!(kind(&error), expected);
        let rendered = format!("{error:?}");
        assert!(!rendered.contains("sensitive body"));
        assert!(!rendered.contains("synthetic-zenkb-client-key"));
        assert_eq!(case.request_count(), 1);
        case.close().await?;
    }
    Ok(())
}

#[tokio::test]
async fn malformed_unknown_and_oversized_bodies_are_rejected() -> Result<()> {
    for mode in 0..5 {
        let case = HttpCase::start().await?;
        let mut response = if mode < 2 {
            Response::raw(200, b"{bad json".to_vec())
        } else {
            Response::raw(if mode == 4 { 403 } else { 200 }, vec![b'x'; 524289])
        };
        if mode == 1 {
            response.advertised_length = Some(524289);
        }
        if mode >= 3 {
            response.chunked = true;
        }
        case.enqueue("/api/v1/capabilities", response);
        let error = case
            .transport()
            .capabilities(case.deadline())
            .await
            .unwrap_err();
        assert_eq!(
            kind(&error),
            if mode == 0 {
                Kind::InvalidResponse
            } else {
                Kind::ResponseLimit
            }
        );
        assert_eq!(case.request_count(), 1);
        case.close().await?;
    }
    Ok(())
}

#[tokio::test]
async fn redirects_never_forward_credentials_to_another_listener() -> Result<()> {
    let trap = std::net::TcpListener::bind("127.0.0.1:0")?;
    trap.set_nonblocking(true)?;
    let case = HttpCase::start().await?;
    let mut response = Response::raw(302, Vec::new());
    response.headers.push((
        "Location".into(),
        format!("http://{}/steal", trap.local_addr()?),
    ));
    case.enqueue("/api/v1/capabilities", response);
    let error = case
        .transport()
        .capabilities(case.deadline())
        .await
        .unwrap_err();
    assert_eq!(kind(&error), Kind::InvalidResponse);
    assert_eq!(case.request_count(), 1);
    assert_eq!(
        trap.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    case.close().await
}

#[tokio::test]
async fn disabled_missing_credentials_and_wrong_scope_make_zero_requests() -> Result<()> {
    for mode in 0..3 {
        let case = HttpCase::start().await?;
        let mut config = (*case.config).clone();
        if mode == 0 {
            config.policy.enabled = false;
        } else if mode == 1 {
            *case.credentials.token.write().unwrap() = None;
        } else {
            *case.credentials.scope.write().unwrap() = CredentialScope::Provider;
        }
        let transport = zen_agent_adapters::ZenKbTransport::new(
            Arc::new(config),
            case.credentials.clone(),
            case.trust.clone(),
        )?;
        assert!(transport.capabilities(case.deadline()).await.is_err());
        assert_eq!(case.request_count(), 0);
        assert_eq!(
            case.credentials
                .resolutions
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        case.close().await?;
    }
    Ok(())
}

#[tokio::test]
async fn every_request_rechecks_revoked_trust_and_rotated_credentials() -> Result<()> {
    let case = HttpCase::start().await?;
    let transport = case.transport();
    transport.capabilities(case.deadline()).await?;
    *case.credentials.token.write().unwrap() = Some("synthetic-rotated-key".into());
    transport.capabilities(case.deadline()).await?;
    let requests = case.requests();
    assert!(requests[0].authorization_matches);
    assert!(requests[1].authorization_matches);
    assert_eq!(
        case.credentials
            .resolutions
            .load(std::sync::atomic::Ordering::SeqCst),
        2
    );
    let mut policy = support::trusted_policy(&case.config)?;
    policy.readiness_state = ExternalSourceTrustReadinessState::Blocked;
    case.trust.upsert_trust_policy(policy).await?;
    let error = transport.capabilities(case.deadline()).await.unwrap_err();
    assert_eq!(kind(&error), Kind::ScopeDenied);
    assert_eq!(case.request_count(), 2);
    case.close().await
}

#[tokio::test]
async fn slow_headers_and_body_share_the_call_deadline_and_close_connection() -> Result<()> {
    for headers in [true, false] {
        let case = HttpCase::start().await?;
        let gate = Arc::new(ResponseGate::default());
        case.enqueue(
            "/api/v1/capabilities",
            Response::slow(headers, gate.clone()),
        );
        let transport = case.transport();
        let deadline = OffsetDateTime::now_utc() + Duration::milliseconds(150);
        let operation = tokio::spawn(async move { transport.capabilities(deadline).await });
        tokio::time::timeout(std::time::Duration::from_secs(2), gate.started.notified()).await?;
        let error = operation.await?.unwrap_err();
        assert_eq!(kind(&error), Kind::Timeout);
        tokio::time::timeout(std::time::Duration::from_secs(2), gate.closed.notified()).await?;
        assert_eq!(case.request_count(), 1);
        case.close().await?;
    }
    Ok(())
}

#[tokio::test]
async fn dropping_a_pending_request_cancels_the_connection_without_retry() -> Result<()> {
    let case = HttpCase::start().await?;
    let gate = Arc::new(ResponseGate::default());
    case.enqueue("/api/v1/capabilities", Response::slow(false, gate.clone()));
    let transport = case.transport();
    let deadline = case.deadline();
    let operation = tokio::spawn(async move { transport.capabilities(deadline).await });
    tokio::time::timeout(std::time::Duration::from_secs(2), gate.started.notified()).await?;
    operation.abort();
    assert!(operation.await.unwrap_err().is_cancelled());
    tokio::time::timeout(std::time::Duration::from_secs(2), gate.closed.notified()).await?;
    assert_eq!(case.request_count(), 1);
    case.close().await
}

#[tokio::test]
async fn management_ready_does_not_hide_missing_retrieval_readiness() -> Result<()> {
    let case = HttpCase::start().await?;
    let mut caps = case.capabilities_fixture();
    caps["features"]["search"]["ready"] = json!(false);
    caps["readiness"]["retrieval"]["ready"] = json!(false);
    caps["readiness"]["retrieval"]["reason"] = json!("model_missing");
    case.enqueue_capabilities(200, caps);
    let probe = case
        .checker()
        .check_backend(&case.scope(), &case.backend_id())
        .await?;
    assert_eq!(probe.state, KnowledgeCheckState::Blocked);
    assert_eq!(case.request_count(), 1);
    case.close().await
}

#[tokio::test]
async fn duplicate_collection_identity_is_rejected_even_if_the_first_is_archived() -> Result<()> {
    let case = HttpCase::start().await?;
    let mut first = support::collections_page(&[support::COLLECTION], Some("next"));
    first["items"][0]["state"] = json!("archived");
    case.enqueue_collections(200, first);
    case.enqueue_collections(200, support::collections_page(&[support::COLLECTION], None));
    let result = case.transport().collections(case.deadline()).await;
    assert!(
        result.is_err(),
        "duplicate identities must not be silently reactivated"
    );
    assert_eq!(kind(&result.unwrap_err()), Kind::InvalidResponse);
    case.close().await
}

#[tokio::test]
async fn dns_must_not_connect_to_any_unapproved_resolved_address() -> Result<()> {
    let case = HttpCase::start().await?;
    let mut config = (*case.config).clone();
    config.allowed_addresses = vec!["192.0.2.1".parse()?];
    config.endpoint = zen_agent_adapters::validate_zenkb_endpoint(
        &format!(
            "https://localhost:{}/api/v1",
            case.config.endpoint.port().unwrap()
        ),
        &config.allowed_addresses,
    )?;
    let transport = zen_agent_adapters::ZenKbTransport::new(
        Arc::new(config),
        case.credentials.clone(),
        case.trust.clone(),
    )?;
    let error = transport.capabilities(case.deadline()).await.unwrap_err();
    assert_eq!(kind(&error), Kind::ScopeDenied);
    assert_eq!(case.request_count(), 0);
    case.close().await
}

#[tokio::test]
async fn expired_deadline_does_not_resolve_secrets_or_send_a_request() -> Result<()> {
    let case = HttpCase::start().await?;
    let error = case
        .transport()
        .capabilities(OffsetDateTime::now_utc() - Duration::seconds(1))
        .await
        .unwrap_err();
    assert_eq!(kind(&error), Kind::Timeout);
    assert_eq!(case.request_count(), 0);
    assert_eq!(
        case.credentials
            .resolutions
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    case.close().await
}

#[tokio::test]
async fn environment_proxy_is_never_used() -> Result<()> {
    struct Restore(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            for (key, value) in &self.0 {
                if let Some(value) = value {
                    std::env::set_var(key, value);
                } else {
                    std::env::remove_var(key);
                }
            }
        }
    }
    let trap = std::net::TcpListener::bind("127.0.0.1:0")?;
    trap.set_nonblocking(true)?;
    let proxy = format!("http://{}", trap.local_addr()?);
    let keys = [
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
        "NO_PROXY",
        "no_proxy",
    ];
    let _restore = Restore(
        keys.iter()
            .map(|key| (*key, std::env::var_os(key)))
            .collect(),
    );
    for key in keys {
        std::env::set_var(
            key,
            if key.eq_ignore_ascii_case("no_proxy") {
                ""
            } else {
                &proxy
            },
        );
    }
    let case = HttpCase::start().await?;
    case.transport().capabilities(case.deadline()).await?;
    assert_eq!(case.request_count(), 1);
    assert_eq!(
        trap.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    case.close().await
}

#[tokio::test]
async fn checker_scope_rejection_sends_no_request() -> Result<()> {
    let case = HttpCase::start().await?;
    let result = case
        .checker()
        .check_backend(
            &case.scope(),
            &zen_agent_domain::KnowledgeBackendId::new("other-backend")?,
        )
        .await;
    assert!(result.is_err());
    assert_eq!(case.request_count(), 0);
    case.close().await
}

#[tokio::test]
async fn explicitly_allowed_partial_readiness_is_degraded_and_never_ready() -> Result<()> {
    let case = HttpCase::start().await?;
    let mut config = (*case.config).clone();
    config.allow_degraded = true;
    let mut caps = case.capabilities_fixture();
    caps["features"]["search"]["ready"] = json!(false);
    caps["readiness"]["retrieval"]["ready"] = json!(false);
    caps["readiness"]["retrieval"]["reason"] = json!("model_missing");
    case.enqueue_capabilities(200, caps);
    let probe = case
        .checker_for(Arc::new(config))
        .check_backend(&case.scope(), &case.backend_id())
        .await?;
    assert_eq!(probe.state, KnowledgeCheckState::Degraded);
    assert_eq!(case.request_count(), 2);
    case.close().await
}

#[tokio::test]
async fn untrusted_tls_certificate_is_rejected_before_any_http_request() -> Result<()> {
    use tokio_rustls::{
        rustls::{
            pki_types::{CertificateDer, PrivatePkcs8KeyDer},
            ServerConfig,
        },
        TlsAcceptor,
    };
    let tls = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(
                include_bytes!("fixtures/mobile/tls-cert.der").to_vec(),
            )],
            PrivatePkcs8KeyDer::from(include_bytes!("fixtures/mobile/tls-key.der").to_vec()).into(),
        )?;
    let acceptor = TlsAcceptor::from(Arc::new(tls));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await?;
        Ok::<bool, anyhow::Error>(acceptor.accept(stream).await.is_err())
    });
    let case = HttpCase::start().await?;
    let mut config = (*case.config).clone();
    config.endpoint = zen_agent_adapters::validate_zenkb_endpoint(
        &format!("https://{address}/api/v1"),
        &config.allowed_addresses,
    )?;
    let transport = zen_agent_adapters::ZenKbTransport::new(
        Arc::new(config),
        case.credentials.clone(),
        case.trust.clone(),
    )?;
    let error = transport.capabilities(case.deadline()).await.unwrap_err();
    assert_eq!(kind(&error), Kind::BackendUnavailable);
    assert!(tokio::time::timeout(std::time::Duration::from_secs(2), server).await???);
    assert_eq!(case.request_count(), 0);
    case.close().await
}

#[tokio::test]
async fn secret_resolution_is_inside_the_same_operation_deadline() -> Result<()> {
    let case = HttpCase::start().await?;
    let gate = Arc::new(ResponseGate::default());
    *case.credentials.resolution_gate.lock().unwrap() = Some(gate.clone());
    let transport = case.transport();
    let deadline = OffsetDateTime::now_utc() + Duration::milliseconds(150);
    let operation = tokio::spawn(async move { transport.capabilities(deadline).await });
    tokio::time::timeout(std::time::Duration::from_secs(2), gate.started.notified()).await?;
    let error = operation.await?.unwrap_err();
    assert_eq!(kind(&error), Kind::Timeout);
    assert_eq!(case.request_count(), 0);
    assert_eq!(
        case.credentials
            .resolutions
            .load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    case.close().await
}

#[tokio::test]
async fn every_trust_dimension_is_checked_before_resolving_a_secret() -> Result<()> {
    use zen_agent_domain::{
        ExternalSourceTrustPolicyId, SecretInjectionMode, SourceTransport, ToolPermissionLevel,
    };
    for mode in 0..7 {
        let case = HttpCase::start().await?;
        let mut policy = support::trusted_policy(&case.config)?;
        match mode {
            0 => policy.policy_id = ExternalSourceTrustPolicyId(uuid::Uuid::new_v4()),
            1 => policy.readiness_state = ExternalSourceTrustReadinessState::NeedsReview,
            2 => policy.allowed_transports = vec![SourceTransport::Stdio],
            3 => policy.allowed_credential_scopes = vec![CredentialScope::Provider],
            4 => policy.allowed_tool_permission_levels = vec![ToolPermissionLevel::Write],
            5 => policy.allow_local_process = true,
            _ => policy.secret_injection_mode = SecretInjectionMode::None,
        }
        case.trust.upsert_trust_policy(policy).await?;
        let error = case
            .transport()
            .capabilities(case.deadline())
            .await
            .unwrap_err();
        assert_eq!(kind(&error), Kind::ScopeDenied);
        assert_eq!(case.request_count(), 0);
        assert_eq!(
            case.credentials
                .resolutions
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        case.close().await?;
    }
    Ok(())
}
