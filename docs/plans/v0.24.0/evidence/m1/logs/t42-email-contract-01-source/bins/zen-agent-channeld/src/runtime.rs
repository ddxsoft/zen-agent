use crate::{
    client::ChanneldServiceClient,
    config::ChanneldConfig,
    feishu_webhook::{feishu_webhook_router, FeishuCallbackForwarder},
    health::{live_health_router, ChanneldHealthSnapshot, SharedRuntimeState},
    supervision::{snapshot_from_runtime, BackoffPolicy, ChanneldRuntimeState},
};
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{net::TcpListener, sync::RwLock, task::JoinSet};
use tokio_util::sync::CancellationToken;
use zen_agent_proto::control::{ForwardFeishuCallbackReply, ForwardFeishuCallbackRequest};

#[derive(Clone)]
struct Bridge {
    client: Arc<RwLock<Option<ChanneldServiceClient>>>,
    state: SharedRuntimeState,
    config: Arc<ChanneldConfig>,
    credential_rejected: Arc<AtomicBool>,
}
impl Bridge {
    async fn connected(&self) {
        let mut state = self.state.write().await;
        if self.credential_rejected.load(Ordering::SeqCst) {
            state.service_connection_state = "credential_rejected".into();
            state.last_error_reason_code = Some("channeld.service.credential_rejected".into());
        } else {
            state.service_connection_state = "connected".into();
            state.last_error_reason_code = self
                .config
                .email_poll
                .enabled
                .then(|| "channeld.email_poll.backend_unavailable".into());
        }
    }
    async fn unavailable(&self) {
        *self.client.write().await = None;
        let mut state = self.state.write().await;
        state.service_connection_state = "backing_off".into();
        state.last_error_reason_code = Some("channeld.service.unavailable".into());
    }
}
#[async_trait]
impl FeishuCallbackForwarder for Bridge {
    async fn forward_feishu_callback(
        &mut self,
        request: ForwardFeishuCallbackRequest,
    ) -> Result<ForwardFeishuCallbackReply> {
        let mut client = self
            .client
            .read()
            .await
            .clone()
            .ok_or_else(|| anyhow!("channeld service unavailable"))?;
        match client.forward_feishu_callback(request).await {
            Ok(reply) => {
                self.credential_rejected.store(false, Ordering::SeqCst);
                self.connected().await;
                Ok(reply)
            }
            Err(error) => {
                let code = error.chain().find_map(|cause| {
                    cause
                        .downcast_ref::<tonic::Status>()
                        .map(tonic::Status::code)
                });
                if code == Some(tonic::Code::Unauthenticated) {
                    self.credential_rejected.store(true, Ordering::SeqCst);
                    self.connected().await;
                } else if matches!(
                    code,
                    Some(
                        tonic::Code::Unavailable
                            | tonic::Code::DeadlineExceeded
                            | tonic::Code::Cancelled
                    )
                ) || error
                    .chain()
                    .any(|cause| cause.to_string().contains("timed out"))
                {
                    self.unavailable().await;
                }
                Err(error)
            }
        }
    }
}

async fn maintain_connection(bridge: Bridge, cancel: CancellationToken) -> Result<()> {
    let backoff = BackoffPolicy::from_config(&bridge.config.supervision);
    let mut failures = 0;
    loop {
        let attempt = async {
            let mut client = match bridge.client.read().await.clone() {
                Some(client) => client,
                None => ChanneldServiceClient::connect(&bridge.config.service).await?,
            };
            client.check_health().await?;
            Ok::<_, anyhow::Error>(client)
        };
        let result = tokio::select! { biased;
            _ = cancel.cancelled() => return Ok(()),
            result = attempt => result,
        };
        let wait = match result {
            Ok(client) => {
                *bridge.client.write().await = Some(client);
                bridge.connected().await;
                failures = 0;
                Duration::from_millis(bridge.config.supervision.health_log_interval_ms)
            }
            Err(_) => {
                bridge.unavailable().await;
                let delay = backoff.next_backoff_ms(failures);
                failures = failures.saturating_add(1);
                Duration::from_millis(delay)
            }
        };
        tokio::select! { biased;
            _ = cancel.cancelled() => return Ok(()),
            _ = tokio::time::sleep(wait) => {},
        }
    }
}

fn worker_result(result: std::result::Result<Result<()>, tokio::task::JoinError>) -> Result<()> {
    match result {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) => Err(anyhow!("channeld.worker.failed")),
        Err(error) if error.is_panic() => Err(anyhow!("channeld.worker.panicked")),
        Err(_) => Err(anyhow!("channeld.worker.cancelled")),
    }
}

async fn supervise<S: std::future::Future<Output = ()>>(
    workers: &mut JoinSet<Result<()>>,
    cancel: &CancellationToken,
    shutdown: S,
    grace: Duration,
) -> Result<()> {
    tokio::pin!(shutdown);
    let mut outcome = tokio::select! { biased;
        _ = &mut shutdown => Ok(()),
        result = workers.join_next(), if !workers.is_empty() => {
            match result {
                Some(result) => worker_result(result).and_then(|_| Err(anyhow!("channeld.worker.stopped"))),
                None => Err(anyhow!("channeld.worker.stopped")),
            }
        }
    };
    cancel.cancel();
    let drained = tokio::time::timeout(grace, async {
        while let Some(result) = workers.join_next().await {
            if let Err(error) = worker_result(result) {
                if outcome.is_ok() {
                    outcome = Err(error);
                }
            }
        }
    })
    .await;
    if drained.is_err() {
        workers.abort_all();
        while workers.join_next().await.is_some() {}
        return Err(anyhow!("channeld.shutdown_timeout"));
    }
    outcome
}

pub(crate) async fn run<S>(config: ChanneldConfig, shutdown: S) -> Result<ChanneldHealthSnapshot>
where
    S: std::future::Future<Output = ()> + Send + 'static,
{
    config.validate()?;
    if config.feishu_webhook.enabled {
        ChanneldServiceClient::validate_bridge_credential(&config.service)?;
    }
    let config = Arc::new(config);
    let state = Arc::new(RwLock::new(ChanneldRuntimeState {
        service_connection_state: if config.feishu_webhook.enabled {
            "connecting"
        } else {
            "disabled"
        }
        .into(),
        listener_state: if config.feishu_webhook.enabled {
            "starting"
        } else {
            "disabled"
        }
        .into(),
        // There is no production mail backend. Never launch the pilot fixture
        // registry from serve or present its fabricated mail as live input.
        poll_state: if config.email_poll.enabled {
            "unavailable"
        } else {
            "disabled"
        }
        .into(),
        last_error_reason_code: config
            .email_poll
            .enabled
            .then(|| "channeld.email_poll.backend_unavailable".into()),
        ..ChanneldRuntimeState::default()
    }));
    let cancel = CancellationToken::new();
    let _cancel_on_drop = cancel.clone().drop_guard();
    let mut workers = JoinSet::new();
    tokio::pin!(shutdown);
    let stopping =
        tokio::select! { biased; _ = &mut shutdown => true, _ = std::future::ready(()) => false };
    if !stopping {
        // Bind all enabled sockets before spawning anything. A later bind error
        // drops earlier sockets without leaving a worker behind.
        let health_listener = if config.health.enabled {
            Some(
                TcpListener::bind(&config.health.listen_addr)
                    .await
                    .context("channeld.health.bind_failed")?,
            )
        } else {
            None
        };
        let webhook_listener = if config.feishu_webhook.enabled {
            Some(
                TcpListener::bind(&config.feishu_webhook.listen_addr)
                    .await
                    .context("channeld.webhook.bind_failed")?,
            )
        } else {
            None
        };
        if let Some(listener) = health_listener {
            let app = live_health_router(config.clone(), state.clone());
            let stop = cancel.clone();
            workers.spawn(async move {
                axum::serve(listener, app)
                    .with_graceful_shutdown(stop.cancelled_owned())
                    .await?;
                Ok(())
            });
        }
        if let Some(listener) = webhook_listener {
            let bridge = Bridge {
                client: Arc::new(RwLock::new(None)),
                state: state.clone(),
                config: config.clone(),
                credential_rejected: Arc::new(AtomicBool::new(false)),
            };
            let connection_cancel = cancel.clone();
            let connection = bridge.clone();
            workers.spawn(async move { maintain_connection(connection, connection_cancel).await });
            let app = feishu_webhook_router(config.feishu_webhook.clone(), bridge);
            let stop = cancel.clone();
            state.write().await.listener_state = "running".into();
            workers.spawn(async move {
                axum::serve(listener, app)
                    .with_graceful_shutdown(stop.cancelled_owned())
                    .await?;
                Ok(())
            });
        }
    }
    let grace = Duration::from_millis(
        config
            .service
            .request_timeout_ms
            .saturating_add(config.service.connect_timeout_ms)
            .min(30_000),
    );
    let result = if stopping {
        Ok(())
    } else {
        supervise(&mut workers, &cancel, &mut shutdown, grace).await
    };
    {
        let mut state = state.write().await;
        state.shutdown_requested = true;
        if config.feishu_webhook.enabled {
            state.listener_state = "stopped".into();
            state.service_connection_state = "stopped".into();
        }
        if config.email_poll.enabled {
            state.poll_state = "stopped".into();
        }
    }
    result?;
    let snapshot = snapshot_from_runtime(&config, &*state.read().await);
    Ok(snapshot)
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;
