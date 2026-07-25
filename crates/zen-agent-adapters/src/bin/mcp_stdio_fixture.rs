use std::io::{self, BufRead, Write};

fn main() {
    let invalid_response = std::env::args().any(|arg| arg == "--invalid-response");
    let delay = std::env::args().any(|arg| arg == "--delay");
    let require_token = std::env::args().any(|arg| arg == "--require-token");
    let no_resources = std::env::args().any(|arg| arg == "--no-resources");
    if require_token && std::env::var("MCP_FIXTURE_TOKEN").as_deref() != Ok("fixture-secret") {
        return;
    }
    let stdin = io::stdin();
    let mut initialized = false;
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(request) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        let method = request
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if method == "notifications/initialized" {
            initialized = true;
            continue;
        }
        let Some(id) = request.get("id").cloned() else {
            continue;
        };
        let result = match method {
            "initialize" => {
                serde_json::json!({"protocolVersion":"2024-11-05","capabilities":{},"serverInfo":{"name":"fixture","version":"1"}})
            }
            "tools/list" if initialized => {
                serde_json::json!({"tools":[{"name":"search_docs","description":"fixture","inputSchema":{"type":"object"},"annotations":{"readOnlyHint":true}}]})
            }
            "resources/list" if initialized && no_resources => {
                write_json(
                    serde_json::json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}}),
                );
                continue;
            }
            "resources/list" if initialized => {
                serde_json::json!({"resources":[{"uri":"fixture://readme","name":"Readme","mimeType":"text/plain"}]})
            }
            "resources/read" if initialized => {
                serde_json::json!({"contents":[{"text":"fixture readme"}]})
            }
            "tools/call" if initialized => {
                serde_json::json!({"content":[{"type":"text","text":"fixture result"}]})
            }
            _ => {
                write_json(
                    serde_json::json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"fixture method unavailable"}}),
                );
                continue;
            }
        };
        if delay && method == "tools/list" {
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
        if invalid_response && method == "tools/list" {
            println!("not-json");
            io::stdout().flush().expect("fixture flush");
        } else {
            write_json(serde_json::json!({"jsonrpc":"2.0","id":id,"result":result}));
        }
    }
}

fn write_json(value: serde_json::Value) {
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{}", value).expect("fixture stdout");
    stdout.flush().expect("fixture flush");
}
