//! Service tracing initialization honoring `RUST_LOG` and `ZEN_LOG_FORMAT=pretty|json`.

use anyhow::{bail, Result};
use tracing_subscriber::EnvFilter;

pub const ENV_LOG_FORMAT: &str = "ZEN_LOG_FORMAT";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFormat {
    Pretty,
    Json,
}

pub fn parse_log_format(raw: Option<&str>) -> Result<LogFormat> {
    match raw.map(str::trim).filter(|value| !value.is_empty()) {
        None => Ok(LogFormat::Pretty),
        Some(value)
            if value.eq_ignore_ascii_case("pretty") || value.eq_ignore_ascii_case("text") =>
        {
            Ok(LogFormat::Pretty)
        }
        Some(value) if value.eq_ignore_ascii_case("json") => Ok(LogFormat::Json),
        Some(other) => {
            bail!("unsupported {ENV_LOG_FORMAT} value `{other}` (expected `pretty` or `json`)")
        }
    }
}

pub fn resolve_env_filter(rust_log: Option<&str>) -> EnvFilter {
    match rust_log.map(str::trim).filter(|value| !value.is_empty()) {
        Some(directive) => EnvFilter::try_new(directive).unwrap_or_else(|_| EnvFilter::new("info")),
        None => EnvFilter::new("info"),
    }
}

pub fn init_tracing() -> Result<()> {
    let format = parse_log_format(std::env::var(ENV_LOG_FORMAT).ok().as_deref())?;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    match format {
        LogFormat::Pretty => {
            let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
        }
        LogFormat::Json => {
            let _ = tracing_subscriber::fmt()
                .json()
                .flatten_event(true)
                .with_env_filter(filter)
                .try_init();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct SharedBuf(Arc<Mutex<Vec<u8>>>);

    struct BufWriter(Arc<Mutex<Vec<u8>>>);

    impl io::Write for BufWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for SharedBuf {
        type Writer = BufWriter;
        fn make_writer(&'a self) -> Self::Writer {
            BufWriter(self.0.clone())
        }
    }

    #[test]
    fn log_format_parsing_handles_defaults_json_and_rejects_unknown() {
        assert_eq!(parse_log_format(None).unwrap(), LogFormat::Pretty);
        assert_eq!(parse_log_format(Some("")).unwrap(), LogFormat::Pretty);
        assert_eq!(parse_log_format(Some("pretty")).unwrap(), LogFormat::Pretty);
        assert_eq!(parse_log_format(Some("JSON")).unwrap(), LogFormat::Json);
        assert!(parse_log_format(Some("xml")).is_err());
    }

    #[test]
    fn json_subscriber_honors_debug_env_filter_and_emits_valid_json() {
        let buf = SharedBuf::default();
        let subscriber = tracing_subscriber::fmt()
            .json()
            .flatten_event(true)
            .with_env_filter(resolve_env_filter(Some("debug")))
            .with_writer(buf.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            tracing::debug!(component = "m0_test", "hello structured log");
        });
        let raw = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
        let line = raw.lines().next().expect("debug line emitted");
        let parsed: serde_json::Value = serde_json::from_str(line).expect("valid json log line");
        assert_eq!(parsed["level"], "DEBUG");
        assert_eq!(parsed["component"], "m0_test");
        assert_eq!(parsed["message"], "hello structured log");
    }
}
