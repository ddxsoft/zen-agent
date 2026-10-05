use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use zen_agent_tui_app::{
    app::{AppState, TerminalAction},
    effect::{Effect, EffectExecutor},
    runtime::{
        run_supervised_runtime, EffectDispatcher, RuntimeDriver, RuntimeIngress, RuntimeRenderer,
    },
};

struct Dispatcher;
impl EffectDispatcher for Dispatcher {
    fn dispatch(&mut self, _: Effect) {}
}
struct Renderer(bool);
impl RuntimeRenderer for Renderer {
    type Error = io::Error;
    fn draw(&mut self, _: &AppState) -> io::Result<()> {
        if self.0 {
            Err(io::Error::other("render failed"))
        } else {
            Ok(())
        }
    }
}

#[tokio::test]
async fn terminal_error_interrupts_runtime_despite_live_timer() {
    let (_executor, completions) = EffectExecutor::new();
    let (ingress, queues) = RuntimeIngress::new(completions);
    let driver = RuntimeDriver::new(AppState::default(), queues, Dispatcher, Renderer(false));
    let stopped = Arc::new(AtomicBool::new(false));
    let terminal = tokio::task::spawn_blocking(|| Err(io::Error::other("terminal read failed")));
    let timer = tokio::spawn(async move {
        let _keep_open = ingress;
        std::future::pending::<()>().await;
    });
    let result = tokio::time::timeout(
        Duration::from_secs(1),
        run_supervised_runtime(driver, terminal, timer, stopped.clone()),
    )
    .await
    .expect("producer error must wake runtime");
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("terminal read failed"));
    assert!(stopped.load(Ordering::Acquire));
}

#[tokio::test]
async fn full_terminal_queue_cannot_block_renderer_failure_shutdown() {
    let (_executor, completions) = EffectExecutor::new();
    let (ingress, queues) = RuntimeIngress::new(completions);
    while ingress
        .try_send_terminal(TerminalAction::Resized {
            width: 80,
            height: 24,
        })
        .is_ok()
    {}
    let driver = RuntimeDriver::new(AppState::default(), queues, Dispatcher, Renderer(true));
    let stopped = Arc::new(AtomicBool::new(false));
    let producer_stop = stopped.clone();
    let terminal = tokio::task::spawn_blocking(move || {
        while !producer_stop.load(Ordering::Acquire) {
            if tokio::runtime::Handle::current()
                .block_on(ingress.send_terminal(TerminalAction::Resized {
                    width: 80,
                    height: 24,
                }))
                .is_err()
            {
                break;
            }
        }
        Ok(())
    });
    let timer = tokio::spawn(std::future::pending::<()>());
    let result = tokio::time::timeout(
        Duration::from_secs(1),
        run_supervised_runtime(driver, terminal, timer, stopped.clone()),
    )
    .await
    .expect("drop receivers before joining producer");
    assert!(result.unwrap_err().to_string().contains("render failed"));
    assert!(stopped.load(Ordering::Acquire));
}
