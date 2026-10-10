#![allow(dead_code)]
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use time::OffsetDateTime;
use zen_agent_adapters::{TavilyWebRetrieval, ValidatedWebConfig};
use zen_agent_core::WebRetrievalProfileConfig;
use zen_agent_domain::*;
use zen_agent_ports::*;

pub const SECRET: &str = "fixture-tavily-secret";
pub struct FixturePool {
    pub fail: bool,
    pub delay_millis: u64,
    pub calls: AtomicUsize,
}
impl FixturePool {
    pub fn ready() -> Arc<Self> {
        Arc::new(Self {
            fail: false,
            delay_millis: 0,
            calls: AtomicUsize::new(0),
        })
    }
}
#[async_trait]
impl CredentialPoolPort for FixturePool {
    async fn resolve_secret(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<ResolvedCredentialSecret> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(request.credential_ref.as_str(), "tavily-main");
        tokio::time::sleep(Duration::from_millis(self.delay_millis)).await;
        if self.fail {
            anyhow::bail!("{SECRET} secret resolve raw error")
        }
        Ok(ResolvedCredentialSecret::new(SECRET.into()))
    }
    async fn get_metadata(
        &self,
        _: CredentialLookupRequest,
    ) -> Result<Option<CredentialMetadataSnapshot>> {
        unreachable!()
    }
    async fn list_metadata(
        &self,
        _: CredentialReadinessQuery,
    ) -> Result<Vec<CredentialMetadataSnapshot>> {
        unreachable!()
    }
    async fn readiness_snapshot(
        &self,
        _: CredentialReadinessQuery,
    ) -> Result<CredentialReadinessSnapshot> {
        unreachable!()
    }
}
pub fn config(cap: u64) -> ValidatedWebConfig {
    let profile = WebRetrievalProfileConfig {
        enabled: true,
        credential_ref: "tavily-main".into(),
        max_response_bytes: cap,
        ..Default::default()
    };
    ValidatedWebConfig::try_from(&profile).unwrap()
}
pub fn deadline() -> OffsetDateTime {
    OffsetDateTime::now_utc() + time::Duration::seconds(5)
}
pub fn input() -> WebSearchInput {
    serde_json::from_value(json!({"query":"Rust 中文文档"})).unwrap()
}
pub fn request(input: WebSearchInput) -> WebSearchRequest {
    WebSearchRequest {
        input,
        deadline: deadline(),
    }
}
pub fn adapter(fixture: &TavilyFixture) -> TavilyWebRetrieval {
    TavilyWebRetrieval::new_for_fixture(config(2097152), FixturePool::ready(), &fixture.endpoint())
        .unwrap()
}
pub fn code(err: &anyhow::Error) -> &str {
    err.downcast_ref::<RetrievalError>()
        .expect("stable typed error")
        .reason_code()
}
pub struct FixtureResponse {
    pub status: u16,
    pub body: Vec<u8>,
    pub delay_millis: u64,
    pub chunk_bytes: usize,
    pub location: Option<String>,
    pub declared_length: Option<usize>,
    pub chunked: bool,
    pub retry_after: Option<String>,
    pub disconnect: bool,
}
impl FixtureResponse {
    pub fn json(value: Value) -> Self {
        Self::bytes(serde_json::to_vec(&value).unwrap())
    }
    pub fn bytes(body: Vec<u8>) -> Self {
        let length = body.len();
        Self {
            status: 200,
            body,
            delay_millis: 0,
            chunk_bytes: 4096,
            location: None,
            declared_length: Some(length),
            chunked: false,
            retry_after: None,
            disconnect: false,
        }
    }
}
#[derive(Clone)]
pub struct CapturedRequest {
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: Value,
}
pub struct TavilyFixture {
    endpoint: String,
    requests: Arc<Mutex<Vec<CapturedRequest>>>,
    stop: Arc<AtomicBool>,
    active: Arc<AtomicUsize>,
    thread: Option<JoinHandle<()>>,
}
impl TavilyFixture {
    pub fn start(responses: Vec<FixtureResponse>) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let endpoint = format!("http://{}", listener.local_addr()?);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let active = Arc::new(AtomicUsize::new(0));
        let records = requests.clone();
        let stopping = stop.clone();
        let connections = active.clone();
        let thread = thread::spawn(move || {
            let queue = Arc::new(Mutex::new(VecDeque::from(responses)));
            let mut workers = Vec::new();
            while !stopping.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let queue = queue.clone();
                        let records = records.clone();
                        let stopping = stopping.clone();
                        let connections = connections.clone();
                        connections.fetch_add(1, Ordering::SeqCst);
                        workers.push(thread::spawn(move || {
                            serve(stream, &queue, &records, &stopping);
                            connections.fetch_sub(1, Ordering::SeqCst);
                        }));
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2))
                    }
                    Err(_) => break,
                }
            }
            for worker in workers {
                worker.join().unwrap();
            }
        });
        Ok(Self {
            endpoint,
            requests,
            stop,
            active,
            thread: Some(thread),
        })
    }
    pub fn endpoint(&self) -> String {
        self.endpoint.clone()
    }
    pub fn request_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
    pub fn requests(&self) -> Vec<CapturedRequest> {
        self.requests.lock().unwrap().clone()
    }
    pub fn active_counter(&self) -> Arc<AtomicUsize> {
        self.active.clone()
    }
}
impl Drop for TavilyFixture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
        assert_eq!(self.active.load(Ordering::SeqCst), 0);
    }
}
fn sleep_cancellable(ms: u64, stop: &AtomicBool) -> bool {
    for _ in 0..ms.div_ceil(2) {
        if stop.load(Ordering::SeqCst) {
            return false;
        }
        thread::sleep(Duration::from_millis(2));
    }
    true
}
fn serve(
    mut stream: TcpStream,
    queue: &Mutex<VecDeque<FixtureResponse>>,
    records: &Mutex<Vec<CapturedRequest>>,
    stop: &AtomicBool,
) {
    stream
        .set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    let mut bytes = Vec::new();
    let mut buffer = [0; 4096];
    let header_end = loop {
        if stop.load(Ordering::SeqCst) || bytes.len() > 65536 {
            return;
        }
        match stream.read(&mut buffer) {
            Ok(0) => return,
            Ok(n) => bytes.extend_from_slice(&buffer[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue
            }
            Err(_) => return,
        }
        if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break end + 4;
        }
    };
    let text = String::from_utf8_lossy(&bytes[..header_end]);
    let mut lines = text.split("\r\n");
    let path = lines
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .to_owned();
    let headers: BTreeMap<String, String> = lines
        .filter_map(|s| s.split_once(':'))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let length: usize = headers
        .get("content-length")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    while bytes.len() < header_end + length {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        match stream.read(&mut buffer) {
            Ok(0) => return,
            Ok(n) => bytes.extend_from_slice(&buffer[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue
            }
            Err(_) => return,
        }
    }
    let body =
        serde_json::from_slice(&bytes[header_end..header_end + length]).unwrap_or(Value::Null);
    records.lock().unwrap().push(CapturedRequest {
        path,
        headers,
        body,
    });
    let Some(response) = queue.lock().unwrap().pop_front() else {
        return;
    };
    if response.disconnect {
        return;
    }
    let mut head = format!(
        "HTTP/1.1 {} Fixture\r\nContent-Type: application/json\r\nConnection: close\r\n",
        response.status
    );
    if response.chunked {
        head.push_str("Transfer-Encoding: chunked\r\n");
    } else if let Some(n) = response.declared_length {
        head.push_str(&format!("Content-Length: {n}\r\n"));
    }
    if let Some(location) = response.location {
        head.push_str(&format!("Location: {location}\r\n"));
    }
    if let Some(retry) = response.retry_after {
        head.push_str(&format!("Retry-After: {retry}\r\n"));
    }
    head.push_str("\r\n");
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    for chunk in response.body.chunks(response.chunk_bytes.max(1)) {
        if !sleep_cancellable(response.delay_millis, stop) {
            return;
        }
        if response.chunked
            && stream
                .write_all(format!("{:x}\r\n", chunk.len()).as_bytes())
                .is_err()
        {
            return;
        }
        if stream.write_all(chunk).is_err() {
            return;
        }
        if response.chunked && stream.write_all(b"\r\n").is_err() {
            return;
        }
    }
    if response.chunked {
        let _ = stream.write_all(b"0\r\n\r\n");
    }
}
