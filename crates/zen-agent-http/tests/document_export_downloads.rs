#[path = "support/document_http.rs"]
mod common;
use axum::body::to_bytes;
use common::*;
#[path = "../../zen-agent-adapters/tests/support/document_bundle.rs"]
#[allow(dead_code)]
mod bundle_bytes;

struct LargeDocument;
#[async_trait::async_trait]
impl zen_agent_ports::document_delivery::DocumentEnginePort for LargeDocument {
    fn identity(
        &self,
    ) -> zen_agent_domain::mobile_access::AccessResult<
        zen_agent_domain::document_delivery::DocumentEngineIdentity,
    > {
        Ok(bundle_bytes::identity())
    }
    async fn execute(
        &self,
        input: zen_agent_domain::document_delivery::DocumentEngineInput,
        _: tokio_util::sync::CancellationToken,
    ) -> zen_agent_domain::mobile_access::AccessResult<
        zen_agent_domain::document_delivery::DocumentEngineOutcome,
    > {
        use zen_agent_domain::document_delivery::*;
        let original = bundle_bytes::bundle(&input);
        // Transport fixture only. Actual renderer validity is exercised in M4.
        let mut pdf = b"%PDF-1.7\n%".to_vec();
        pdf.extend(vec![b'x'; 131072]);
        pdf.extend_from_slice(b"\n%%EOF");
        let mut manifest = original.manifest().clone();
        manifest.files[0].bytes = pdf.len() as u64;
        manifest.files[0].sha256 = document_sha256(&pdf);
        Ok(DocumentEngineOutcome::Completed(DocumentBundle::new(
            &input,
            manifest,
            pdf,
            original.pages().to_vec(),
        )?))
    }
}

#[tokio::test]
async fn binary_transport_exceeds_json_budget_and_slow_partial_reads_expire() {
    use futures::StreamExt;
    use std::sync::Arc;
    let mut f = common::delivery::fixture(true, false, false, false, false).await;
    f.service = zen_agent_app::document_delivery::service::DocumentDeliveryService::from_access(
        &f.content.access,
        f.content.store.clone(),
        f.content.store.clone(),
        Arc::new(LargeDocument),
    );
    let access = Arc::try_unwrap(f.content.access).ok().unwrap();
    f.content.access = Arc::new(access.with_documents(Arc::new(f.service.clone())));
    let router = zen_agent_http::router(zen_agent_http::HttpState::new(f.content.access.clone()));
    let id = ready(&f, &router).await;
    let path = format!("/api/v1/document-exports/{id}/file");
    let response = request(&router, "GET", &path, Some("fixture-a"), "", None).await;
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 8 * 1024 * 1024)
        .await
        .unwrap();
    assert!(bytes.len() > 65536);
    let view = f.service.get(&f.content.principal, &id).await.unwrap();
    assert_eq!(
        view.pdf_sha256.as_deref(),
        Some(zen_agent_domain::document_delivery::document_sha256(&bytes).as_str())
    );
    let response = request(&router, "GET", &path, Some("fixture-a"), "", None).await;
    let mut stream = response.into_body().into_data_stream();
    assert_eq!(stream.next().await.unwrap().unwrap().len(), 16384);
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(31)).await;
    assert!(stream.next().await.unwrap().is_err());
    tokio::time::resume();
    drop(stream);
    assert_eq!(
        request(&router, "GET", &path, Some("fixture-a"), "", None)
            .await
            .status(),
        200
    );
}

#[tokio::test]
async fn binary_headers_ranges_pages_and_identity_are_enforced() {
    let (f, router) = fixture(true).await;
    let id = ready(&f, &router).await;
    let base = format!("/api/v1/document-exports/{id}");
    let baseline = f.model_calls();
    let starts = f.worker_starts();
    for (suffix, mime, magic) in [
        ("/file", "application/pdf", b"%PDF-".as_slice()),
        ("/pages/1", "image/png", b"\x89PNG\r\n\x1a\n".as_slice()),
    ] {
        let path = format!("{base}{suffix}");
        let response = request(&router, "GET", &path, Some("fixture-a"), "", None).await;
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], mime);
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
        if suffix == "/file" {
            assert_eq!(
                response.headers()["content-disposition"],
                format!("attachment; filename=\"report-{id}.pdf\"")
            );
        }
        let size = response.headers()["content-length"]
            .to_str()
            .unwrap()
            .parse::<usize>()
            .unwrap();
        let bytes = to_bytes(response.into_body(), 16 * 1024 * 1024)
            .await
            .unwrap();
        assert_eq!(size, bytes.len());
        assert!(bytes.starts_with(magic));
        for range in ["bytes=0-1", "bytes=0-", "invalid"] {
            assert_eq!(
                request(&router, "GET", &path, Some("fixture-a"), "", Some(range))
                    .await
                    .status(),
                416
            );
        }
        assert_eq!(
            request(
                &router,
                "GET",
                &path,
                Some("fixture-b"),
                "",
                Some("bytes=0-1")
            )
            .await
            .status(),
            404
        );
        assert_eq!(
            request(&router, "GET", &path, None, "", None)
                .await
                .status(),
            401
        );
    }
    for page in ["0", "2", "21", "65536", "-1", "bad"] {
        assert_eq!(
            request(
                &router,
                "GET",
                &format!("{base}/pages/{page}"),
                Some("fixture-a"),
                "",
                None
            )
            .await
            .status(),
            404
        );
    }
    f.content
        .enabled
        .store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        request(
            &router,
            "GET",
            &format!("{base}/file"),
            Some("fixture-a"),
            "",
            None
        )
        .await
        .status(),
        403
    );
    assert_eq!(f.model_calls(), baseline);
    assert_eq!(f.worker_starts(), starts);
}

#[tokio::test]
async fn two_global_download_slots_live_until_body_consumption_or_drop() {
    let (f, router) = fixture(true).await;
    let id = ready(&f, &router).await;
    let path = format!("/api/v1/document-exports/{id}/file");
    let preview = format!("/api/v1/document-exports/{id}/pages/1");
    let first = request(&router, "GET", &path, Some("fixture-a"), "", None).await;
    let second = request(&router, "GET", &preview, Some("fixture-a"), "", None).await;
    assert_eq!(first.status(), 200);
    assert_eq!(second.status(), 200);
    assert_eq!(
        request(&router, "GET", &path, Some("fixture-a"), "", None)
            .await
            .status(),
        429
    );
    drop(first);
    let third = request(&router, "GET", &path, Some("fixture-a"), "", None).await;
    assert_eq!(third.status(), 200);
    to_bytes(second.into_body(), 1024).await.unwrap();
    assert_eq!(
        request(&router, "GET", &preview, Some("fixture-a"), "", None)
            .await
            .status(),
        200
    );
    drop(third);
}

#[tokio::test]
async fn an_unpolled_response_expires_and_releases_capacity_after_thirty_seconds() {
    let (f, router) = fixture(true).await;
    let id = ready(&f, &router).await;
    let path = format!("/api/v1/document-exports/{id}/file");
    let first = request(&router, "GET", &path, Some("fixture-a"), "", None).await;
    let second = request(&router, "GET", &path, Some("fixture-a"), "", None).await;
    assert_eq!(first.status(), 200);
    assert_eq!(second.status(), 200);
    // Pause only after SQLite I/O: its blocking worker uses real wall time.
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(31)).await;
    tokio::task::yield_now().await;
    tokio::time::resume();
    assert_eq!(
        request(&router, "GET", &path, Some("fixture-a"), "", None)
            .await
            .status(),
        200
    );
    assert!(to_bytes(first.into_body(), 1024).await.is_err());
    drop(second);
}
