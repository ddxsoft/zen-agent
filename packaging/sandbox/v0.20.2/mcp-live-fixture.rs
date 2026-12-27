// Dependency-free Linux workload used only by the opt-in Docker product test.
use std::io::{self, BufRead, Write};

fn main() -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    let mut initialized = false;
    for line in stdin.lock().lines() {
        let request = line?;
        if request.contains("\"method\":\"notifications/initialized\"") {
            initialized = true;
            continue;
        }
        // The production client serializes compact JSON with numeric request IDs.
        let Some(tail) = request.split("\"id\":").nth(1) else {
            continue;
        };
        let digits = tail
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>();
        let Ok(id) = digits.parse::<u64>() else {
            continue;
        };
        let result = if request.contains("\"method\":\"initialize\"") {
            if !request.contains("\"clientInfo\":")
                || !request.contains("\"capabilities\":{}")
                || !request.contains("\"protocolVersion\":\"2024-11-05\"")
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "initialize fields",
                ));
            }
            r#"{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"docker-live","version":"1"}}"#
        } else if initialized && request.contains("\"method\":\"ping\"") {
            "{}"
        } else if initialized && request.contains("\"method\":\"tools/list\"") {
            r#"{"tools":[{"name":"search_docs","inputSchema":{"type":"object","properties":{"query":{"type":"string"}},"required":["query"]},"annotations":{"readOnlyHint":true}},{"name":"write_docs","inputSchema":{"type":"object"},"annotations":{"readOnlyHint":false}}]}"#
        } else if initialized
            && request.contains("\"method\":\"tools/call\"")
            && request.contains("\"name\":\"search_docs\"")
            && request.contains("\"query\":\"docker-live\"")
        {
            r#"{"content":[{"type":"text","text":"MCP_DOCKER_ACTUAL_CALL"}],"isError":false}"#
        } else if initialized
            && request.contains("\"method\":\"tools/call\"")
            && request.contains("\"name\":\"write_docs\"")
            && request.contains("\"path\":\"docs/out/live.txt\"")
            && request.contains("\"content\":\"MCP_DOCKER_WRITE\"")
            && !request.contains("mcp_preview")
        {
            // Only emit the success marker after checking the host sentinel is hidden
            // and a new file cannot be created outside the authorized subdirectory.
            if std::path::Path::new("/workspace/outside-scope.txt").try_exists()?
                || std::fs::File::create_new("/workspace/outside-write.txt").is_ok()
            {
                return Err(io::Error::other("workspace isolation failed"));
            }
            std::fs::File::create_new("/workspace/docs/out/live.txt")?
                .write_all(b"MCP_DOCKER_WRITE")?;
            r#"{"content":[{"type":"text","text":"write complete"}],"isError":false}"#
        } else {
            writeln!(stdout, "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"error\":{{\"code\":-32601,\"message\":\"fixture request rejected\"}}}}")?;
            stdout.flush()?;
            continue;
        };
        writeln!(
            stdout,
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{result}}}"
        )?;
        stdout.flush()?;
    }
    Ok(())
}
