use anyhow::{anyhow, Result};
use std::collections::BTreeMap;
use std::future::Future;
use tokio::net::{TcpListener, TcpStream};
use zen_agent_app::{FeishuCallbackIngressRequest, SqliteSessionRuntimeAppService};
use zen_agent_ports::{FeishuCallbackHeaders, FeishuCallbackVerifierPort};

const MAX_CALLBACK_BODY_BYTES: usize = 256 * 1024;

pub async fn serve_feishu_callback_http_with_listener_shutdown<V, F>(
    listener: TcpListener,
    app: SqliteSessionRuntimeAppService,
    verifier: V,
    shutdown: F,
) -> Result<()>
where
    V: FeishuCallbackVerifierPort + Clone + Send + Sync + 'static,
    F: Future<Output = ()> + Send + 'static,
{
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            _ = &mut shutdown => return Ok(()),
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                let app = app.clone();
                let verifier = verifier.clone();
                tokio::spawn(async move {
                    let _ = handle_connection(stream, app, verifier).await;
                });
            }
        }
    }
}

async fn handle_connection<V>(
    mut stream: TcpStream,
    app: SqliteSessionRuntimeAppService,
    verifier: V,
) -> Result<()>
where
    V: FeishuCallbackVerifierPort,
{
    let request = read_http_request(&mut stream).await?;
    let response = handle_request(request, app, &verifier).await;
    write_all(&mut stream, response.as_bytes()).await?;
    Ok(())
}

async fn handle_request<V>(
    request: RawHttpRequest,
    app: SqliteSessionRuntimeAppService,
    verifier: &V,
) -> String
where
    V: FeishuCallbackVerifierPort,
{
    let Some(adapter_id) = route_adapter_id(&request.path) else {
        return http_response(
            404,
            r#"{"ok":false,"reason_code":"channel.feishu.route.invalid"}"#,
        );
    };
    if request.method != "POST" {
        return http_response(
            405,
            r#"{"ok":false,"reason_code":"channel.feishu.method.invalid"}"#,
        );
    }
    if request.body.len() > MAX_CALLBACK_BODY_BYTES {
        return http_response(
            413,
            r#"{"ok":false,"reason_code":"channel.feishu.body.too_large"}"#,
        );
    }

    match app
        .submit_feishu_callback_ingress(
            FeishuCallbackIngressRequest {
                adapter_id,
                raw_body: request.body,
                headers: FeishuCallbackHeaders {
                    timestamp: request.headers.get("x-lark-request-timestamp").cloned(),
                    nonce: request.headers.get("x-lark-request-nonce").cloned(),
                    signature: request.headers.get("x-lark-signature").cloned(),
                },
                received_at: time::OffsetDateTime::now_utc(),
            },
            verifier,
        )
        .await
    {
        Ok(result) => http_response(result.http_status_hint, &result.response_json),
        Err(_) => http_response(
            500,
            r#"{"ok":false,"reason_code":"channel.feishu.callback.failed"}"#,
        ),
    }
}

fn route_adapter_id(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        ["", "channels", "feishu", adapter_id, "callback"] if !adapter_id.is_empty() => {
            Some((*adapter_id).to_owned())
        }
        _ => None,
    }
}

fn http_response(status: u16, body: &str) -> String {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        _ => "Internal Server Error",
    };
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

#[derive(Debug)]
struct RawHttpRequest {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

async fn read_http_request(stream: &mut TcpStream) -> Result<RawHttpRequest> {
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        stream.readable().await?;
        match stream.try_read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buffer.extend_from_slice(&chunk[..n]);
                if let Some(request) = try_parse_request(&buffer)? {
                    return Ok(request);
                }
                if buffer.len() > MAX_CALLBACK_BODY_BYTES + 8192 {
                    return Err(anyhow!("callback request too large"));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(anyhow!("incomplete http request"))
}

fn try_parse_request(buffer: &[u8]) -> Result<Option<RawHttpRequest>> {
    let Some(header_end) = find_header_end(buffer) else {
        return Ok(None);
    };
    let header_text = std::str::from_utf8(&buffer[..header_end])?;
    let mut lines = header_text.split("\r\n");
    let request_line = lines
        .next()
        .ok_or_else(|| anyhow!("missing request line"))?;
    let mut request_parts = request_line.split_whitespace();
    let method = request_parts
        .next()
        .ok_or_else(|| anyhow!("missing method"))?
        .to_owned();
    let path = request_parts
        .next()
        .ok_or_else(|| anyhow!("missing path"))?
        .to_owned();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let content_length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let body_start = header_end + 4;
    if buffer.len() < body_start + content_length {
        return Ok(None);
    }
    Ok(Some(RawHttpRequest {
        method,
        path,
        headers,
        body: buffer[body_start..body_start + content_length].to_vec(),
    }))
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

async fn write_all(stream: &mut TcpStream, mut bytes: &[u8]) -> Result<()> {
    while !bytes.is_empty() {
        stream.writable().await?;
        match stream.try_write(bytes) {
            Ok(0) => return Err(anyhow!("http response write closed")),
            Ok(n) => bytes = &bytes[n..],
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
