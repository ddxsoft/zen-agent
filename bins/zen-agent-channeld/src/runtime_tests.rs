use super::*;

#[tokio::test]
async fn v024_t42_worker_failure_cancels_and_joins_siblings() -> Result<()> {
    for panic in [false, true] {
        let cancel = CancellationToken::new();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let mut workers = JoinSet::new();
        let sibling_cancel = cancel.clone();
        let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let observed = dropped.clone();
        workers.spawn(async move {
            let _listener = listener;
            sibling_cancel.cancelled().await;
            observed.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        });
        workers.spawn(async move {
            if panic {
                panic!("synthetic worker panic");
            }
            anyhow::bail!("synthetic private worker error")
        });
        let result = supervise(
            &mut workers,
            &cancel,
            std::future::pending(),
            Duration::from_millis(100),
        )
        .await;
        assert!(result.is_err());
        assert!(cancel.is_cancelled());
        assert!(workers.is_empty());
        assert!(dropped.load(std::sync::atomic::Ordering::SeqCst));
        tokio::net::TcpListener::bind(address).await?;
        assert!(!result.unwrap_err().to_string().contains("private"));
    }
    Ok(())
}

#[tokio::test]
async fn v024_t42_shutdown_deadline_aborts_unfinished_workers() -> Result<()> {
    let cancel = CancellationToken::new();
    let mut workers = JoinSet::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    workers.spawn(async move {
        let _listener = listener;
        std::future::pending::<Result<()>>().await
    });
    let result = supervise(&mut workers, &cancel, async {}, Duration::from_millis(30)).await;
    assert!(result.unwrap_err().to_string().contains("shutdown_timeout"));
    assert!(workers.is_empty());
    tokio::net::TcpListener::bind(address).await?;
    Ok(())
}
