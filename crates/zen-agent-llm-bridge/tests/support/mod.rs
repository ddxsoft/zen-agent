#![allow(dead_code)]

use anyhow::Result;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

#[derive(Debug, Clone)]
pub struct CapturedRequest {
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl CapturedRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponseSpec {
    status_code: u16,
    body: String,
    delay: Duration,
}

impl HttpResponseSpec {
    pub fn json(status_code: u16, body: &str) -> Self {
        Self {
            status_code,
            body: body.to_owned(),
            delay: Duration::from_millis(0),
        }
    }

    pub fn raw(status_code: u16, body: String) -> Self {
        Self {
            status_code,
            body,
            delay: Duration::from_millis(0),
        }
    }

    pub fn delayed_json(status_code: u16, body: &str, delay: Duration) -> Self {
        Self {
            status_code,
            body: body.to_owned(),
            delay,
        }
    }
}

pub struct TestHttpServer {
    base_url: String,
    captured: Arc<Mutex<Vec<CapturedRequest>>>,
}

impl TestHttpServer {
    pub async fn spawn(responses: Vec<HttpResponseSpec>) -> Result<Self> {
        let captured = Arc::new(Mutex::new(Vec::new()));
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let response_specs = Arc::new(Mutex::new(responses));
        let captured_for_task = captured.clone();

        tokio::spawn(async move {
            loop {
                let (mut socket, _) = match listener.accept().await {
                    Ok(value) => value,
                    Err(_) => break,
                };
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 4096];
                let header_end;
                loop {
                    let read = match socket.read(&mut chunk).await {
                        Ok(read) => read,
                        Err(_) => return,
                    };
                    if read == 0 {
                        return;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                    if let Some(pos) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                        header_end = pos + 4;
                        break;
                    }
                }

                let header_text = String::from_utf8_lossy(&buffer[..header_end]);
                let (path, headers, content_length) = parse_headers(&header_text);
                while buffer.len() < header_end + content_length {
                    let read = match socket.read(&mut chunk).await {
                        Ok(read) => read,
                        Err(_) => return,
                    };
                    if read == 0 {
                        break;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                }

                captured_for_task.lock().await.push(CapturedRequest {
                    path,
                    headers,
                    body: buffer[header_end..header_end + content_length].to_vec(),
                });

                let spec = {
                    let mut guard = response_specs.lock().await;
                    if guard.is_empty() {
                        return;
                    }
                    guard.remove(0)
                };
                if !spec.delay.is_zero() {
                    tokio::time::sleep(spec.delay).await;
                }
                let status_text = match spec.status_code {
                    200 => "OK",
                    400 => "Bad Request",
                    401 => "Unauthorized",
                    403 => "Forbidden",
                    429 => "Too Many Requests",
                    502 => "Bad Gateway",
                    _ => "Error",
                };
                let response = format!(
                    "HTTP/1.1 {} {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    spec.status_code,
                    status_text,
                    spec.body.len(),
                    spec.body
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });

        Ok(Self {
            base_url: format!("http://{addr}"),
            captured,
        })
    }

    pub fn base_url(&self) -> String {
        self.base_url.clone()
    }

    pub fn base_url_with_path(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    pub async fn requests(&self) -> Vec<CapturedRequest> {
        self.captured.lock().await.clone()
    }
}

fn parse_headers(header_text: &str) -> (String, HashMap<String, String>, usize) {
    let mut lines = header_text.lines();
    let request_line = lines.next().unwrap_or_default();
    let path = request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    let mut headers = HashMap::new();
    let mut content_length = 0;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim().to_owned();
        if name == "content-length" {
            content_length = value.parse::<usize>().unwrap_or(0);
        }
        headers.insert(name, value);
    }
    (path, headers, content_length)
}
