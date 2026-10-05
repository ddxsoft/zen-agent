use anyhow::{anyhow, ensure, Result};
#[derive(Debug, Clone)]
pub(crate) struct SseEvent {
    pub event_type: String,
    pub data: String,
}
pub(crate) struct SseParser {
    limit: usize,
    bytes: usize,
    line: Vec<u8>,
    event_type: String,
    data: Vec<String>,
}
impl SseParser {
    pub fn new(limit: u64) -> Result<Self> {
        let limit = usize::try_from(limit).map_err(|_| anyhow!("mcp.sse.event_too_large"))?;
        ensure!(limit > 0, "mcp.sse.event_too_large");
        Ok(Self {
            limit,
            bytes: 0,
            line: vec![],
            event_type: String::new(),
            data: vec![],
        })
    }
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<SseEvent>> {
        let mut events = vec![];
        for &byte in chunk {
            self.bytes = self
                .bytes
                .checked_add(1)
                .ok_or_else(|| anyhow!("mcp.sse.event_too_large"))?;
            ensure!(self.bytes <= self.limit, "mcp.sse.event_too_large");
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            if self.line.last() == Some(&b'\r') {
                self.line.pop();
            }
            let line =
                std::str::from_utf8(&self.line).map_err(|_| anyhow!("mcp.sse.event_malformed"))?;
            if line.is_empty() {
                if !self.data.is_empty() {
                    events.push(SseEvent {
                        event_type: if self.event_type.is_empty() {
                            "message".into()
                        } else {
                            std::mem::take(&mut self.event_type)
                        },
                        data: self.data.join("\n"),
                    });
                }
                self.data.clear();
                self.event_type.clear();
                self.bytes = 0;
            } else if !line.starts_with(':') {
                let (field, value) = line.split_once(':').unwrap_or((line, ""));
                let value = value.strip_prefix(' ').unwrap_or(value);
                match field {
                    "event" => self.event_type = value.to_owned(),
                    "data" => self.data.push(value.to_owned()),
                    _ => {}
                }
            }
            self.line.clear();
        }
        Ok(events)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handles_byte_splits_crlf_comments_multiline_and_multiple_events() {
        let bytes =
            ": keepalive\r\n\r\nevent: endpoint\r\ndata: /rpc\r\n\r\ndata: 中文\ndata: more\n\n"
                .as_bytes();
        let mut parser = SseParser::new(128).unwrap();
        let mut events = vec![];
        for byte in bytes {
            events.extend(parser.push(&[*byte]).unwrap());
        }
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].event_type, "endpoint");
        assert_eq!(events[1].data, "中文\nmore");
        assert!(SseParser::new(8).unwrap().push(b"data: 123456789").is_err());
    }
}
