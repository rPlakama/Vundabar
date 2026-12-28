//! Incremental spec-compliant Server-Sent Events (SSE) parser.
//!
//! Works directly on raw `Bytes` chunks from `reqwest::Response::chunk()` so
//! `vundabar-desktop` needs zero extra streaming crates. Handles arbitrary chunk
//! splits (including mid-UTF-8 sequences), CRLF/LF newlines, comments, and
//! multi-line `data:` concatenation.

/// One decoded SSE event ready for JSON deserialization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSseMessage {
    pub event: Option<String>,
    pub id: Option<String>,
    pub data: String,
}

/// Stateful incremental SSE parser.
#[derive(Debug, Default)]
pub struct SseParser {
    byte_buf: Vec<u8>,
    event_name: Option<String>,
    event_id: Option<String>,
    data_lines: Vec<String>,
}

impl SseParser {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a raw byte chunk and return all complete SSE messages emitted.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<RawSseMessage> {
        self.byte_buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        while let Some(pos) = self.byte_buf.iter().position(|b| *b == b'\n') {
            let mut line_bytes = self.byte_buf.drain(..=pos).collect::<Vec<u8>>();
            if line_bytes.ends_with(b"\n") {
                let _ = line_bytes.pop();
            }
            if line_bytes.ends_with(b"\r") {
                let _ = line_bytes.pop();
            }
            let line = String::from_utf8_lossy(&line_bytes);
            if let Some(msg) = self.process_line(&line) {
                out.push(msg);
            }
        }
        out
    }

    fn process_line(&mut self, line: &str) -> Option<RawSseMessage> {
        if line.is_empty() {
            if self.data_lines.is_empty() {
                self.event_name = None;
                return None;
            }
            let data = self.data_lines.join("\n");
            self.data_lines.clear();
            let event = self.event_name.take();
            let id = self.event_id.take();
            return Some(RawSseMessage { event, id, data });
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, raw_val) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "data" => self.data_lines.push(raw_val.to_owned()),
            "event" => self.event_name = Some(raw_val.to_owned()),
            "id" if !raw_val.contains('\0') => self.event_id = Some(raw_val.to_owned()),
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_split_chunks_multiline_crlf_and_comments() {
        let mut parser = SseParser::new();
        assert!(parser.feed(b": heartbeat\r\n").is_empty());
        assert!(parser.feed(b"event: scan\nda").is_empty());
        let msgs = parser.feed("ta: {\"ok\":true,\ndata: \"label\":\"olá\"}\r\n\r\n".as_bytes());
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].event.as_deref(), Some("scan"));
        assert_eq!(msgs[0].data, "{\"ok\":true,\n\"label\":\"olá\"}");
    }

    #[test]
    fn handles_utf8_split_across_chunks() {
        let mut parser = SseParser::new();
        let full = "data: 日本語\n\n".as_bytes();
        let mut got = Vec::new();
        for b in full.chunks(2) {
            got.extend(parser.feed(b));
        }
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].data, "日本語");
    }
}
