use anyhow::{anyhow, ensure, Result};
use std::{net::SocketAddr, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::{oneshot, Mutex},
};
use zen_agent_ports::{
    McpOAuthPkceCallback, McpOAuthPkceCallbackListenerFactoryPort, McpOAuthPkceCallbackSessionPort,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpPkceCallback {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
}

pub struct McpPkceLoopbackCallbackListener {
    redirect_uri: String,
    callback_address: String,
    receiver: Mutex<Option<oneshot::Receiver<Result<McpPkceCallback>>>>,
}

impl std::fmt::Debug for McpPkceLoopbackCallbackListener {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpPkceLoopbackCallbackListener")
            .field("redirect_uri", &self.redirect_uri)
            .field("callback_address", &self.callback_address)
            .finish_non_exhaustive()
    }
}

impl McpPkceLoopbackCallbackListener {
    pub async fn bind_random_loopback() -> Result<Self> {
        Self::bind("127.0.0.1:0").await
    }

    pub async fn bind(address: &str) -> Result<Self> {
        ensure_loopback_address(address)?;
        let listener = TcpListener::bind(address)
            .await
            .map_err(|_| anyhow!("mcp.authorization.callback_bind_failed"))?;
        let local_addr = listener
            .local_addr()
            .map_err(|_| anyhow!("mcp.authorization.callback_bind_failed"))?;
        ensure!(
            local_addr.ip().is_loopback(),
            "mcp.authorization.redirect_uri_invalid"
        );

        let (sender, receiver) = oneshot::channel();
        tokio::spawn(async move {
            let result = accept_one_callback(listener).await;
            let _ = sender.send(result);
        });

        let callback_address = callback_address(local_addr);
        Ok(Self {
            redirect_uri: format!("http://{callback_address}/callback"),
            callback_address,
            receiver: Mutex::new(Some(receiver)),
        })
    }

    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    pub fn callback_address(&self) -> &str {
        &self.callback_address
    }

    pub async fn wait_for_callback(&self, timeout: Duration) -> Result<McpPkceCallback> {
        let receiver = self
            .receiver
            .lock()
            .await
            .take()
            .ok_or_else(|| anyhow!("mcp.authorization.job_replayed"))?;
        tokio::time::timeout(timeout, receiver)
            .await
            .map_err(|_| anyhow!("mcp.authorization.callback_timeout"))?
            .map_err(|_| anyhow!("mcp.authorization.callback_timeout"))?
    }
}

#[derive(Debug, Default, Clone)]
pub struct McpPkceLoopbackCallbackListenerFactory;

#[async_trait::async_trait]
impl McpOAuthPkceCallbackListenerFactoryPort for McpPkceLoopbackCallbackListenerFactory {
    async fn bind_random_loopback(
        &self,
    ) -> Result<std::sync::Arc<dyn McpOAuthPkceCallbackSessionPort>> {
        Ok(std::sync::Arc::new(
            McpPkceLoopbackCallbackListener::bind_random_loopback().await?,
        ))
    }
}

#[async_trait::async_trait]
impl McpOAuthPkceCallbackSessionPort for McpPkceLoopbackCallbackListener {
    fn redirect_uri(&self) -> &str {
        self.redirect_uri()
    }

    fn callback_address(&self) -> &str {
        self.callback_address()
    }

    async fn wait_for_callback(&self, timeout: Duration) -> Result<McpOAuthPkceCallback> {
        let callback = self.wait_for_callback(timeout).await?;
        if callback.error.is_some() {
            return Err(anyhow!("mcp.authorization.code_exchange_failed"));
        }
        let authorization_code = callback
            .code
            .ok_or_else(|| anyhow!("mcp.authorization.redirect_uri_invalid"))?;
        let state = callback
            .state
            .ok_or_else(|| anyhow!("mcp.authorization.redirect_uri_invalid"))?;
        Ok(McpOAuthPkceCallback {
            authorization_code,
            state,
        })
    }
}

async fn accept_one_callback(listener: TcpListener) -> Result<McpPkceCallback> {
    let (mut socket, _) = listener
        .accept()
        .await
        .map_err(|_| anyhow!("mcp.authorization.callback_bind_failed"))?;
    let mut buffer = vec![0; 8192];
    let read = socket
        .read(&mut buffer)
        .await
        .map_err(|_| anyhow!("mcp.authorization.redirect_uri_invalid"))?;
    let request = String::from_utf8_lossy(&buffer[..read]);
    let first_line = request
        .lines()
        .next()
        .ok_or_else(|| anyhow!("mcp.authorization.redirect_uri_invalid"))?;
    let callback = parse_callback_request(first_line);
    let status = if callback.is_ok() {
        "HTTP/1.1 200 OK"
    } else {
        "HTTP/1.1 400 Bad Request"
    };
    let body = if callback.is_ok() {
        "OK"
    } else {
        "Bad Request"
    };
    let response = format!(
        "{status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = socket.write_all(response.as_bytes()).await;
    callback
}

fn parse_callback_request(first_line: &str) -> Result<McpPkceCallback> {
    let mut parts = first_line.split_ascii_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    ensure!(
        method == "GET" && target.starts_with("/callback"),
        "mcp.authorization.redirect_uri_invalid"
    );
    let query = target.split_once('?').map(|(_, query)| query).unwrap_or("");
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        match key {
            "code" => code = Some(percent_decode(value)?),
            "state" => state = Some(percent_decode(value)?),
            "error" => error = Some(percent_decode(value)?),
            _ => {}
        }
    }
    Ok(McpPkceCallback { code, state, error })
}

fn percent_decode(value: &str) -> Result<String> {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                output.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3])
                    .map_err(|_| anyhow!("mcp.authorization.redirect_uri_invalid"))?;
                let decoded = u8::from_str_radix(hex, 16)
                    .map_err(|_| anyhow!("mcp.authorization.redirect_uri_invalid"))?;
                output.push(decoded);
                index += 3;
            }
            byte => {
                output.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(output).map_err(|_| anyhow!("mcp.authorization.redirect_uri_invalid"))
}

fn ensure_loopback_address(address: &str) -> Result<()> {
    let parsed: SocketAddr = address
        .parse()
        .map_err(|_| anyhow!("mcp.authorization.redirect_uri_invalid"))?;
    ensure!(
        parsed.ip().is_loopback(),
        "mcp.authorization.redirect_uri_invalid"
    );
    Ok(())
}

fn callback_address(address: SocketAddr) -> String {
    if address.is_ipv6() {
        format!("[{}]:{}", address.ip(), address.port())
    } else {
        address.to_string()
    }
}
