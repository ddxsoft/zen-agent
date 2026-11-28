pub mod init_runtime;

#[cfg(feature = "init-runtime")]
pub use init_runtime::{run_bridge, run_image_bridge};
pub use init_runtime::{BundleFile, InitError, WorkloadBundleManifest};

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const MAX_HEADER_HARD: usize = 64 * 1024;
const MAX_FRAME_HARD: usize = 1024 * 1024;
const MAX_REPLY_HARD: usize = 16 * 1024 * 1024;
const MAX_ARGV_COUNT: usize = 128;
const MAX_ARGV_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProtocolLimits {
    max_header_bytes: usize,
    max_frame_bytes: usize,
    max_activation_stdin_bytes: usize,
    max_reply_bytes: usize,
}

impl ProtocolLimits {
    pub fn new(
        max_header_bytes: usize,
        max_frame_bytes: usize,
        max_activation_stdin_bytes: usize,
        max_reply_bytes: usize,
    ) -> Result<Self, ProtocolViolation> {
        if !(1..=MAX_HEADER_HARD).contains(&max_header_bytes)
            || !(1..=MAX_FRAME_HARD).contains(&max_frame_bytes)
            || !(1..=MAX_FRAME_HARD).contains(&max_activation_stdin_bytes)
            || !(1..=MAX_REPLY_HARD).contains(&max_reply_bytes)
        {
            return Err(ProtocolViolation::InvalidLimits);
        }
        Ok(Self {
            max_header_bytes,
            max_frame_bytes,
            max_activation_stdin_bytes,
            max_reply_bytes,
        })
    }

    pub const fn max_frame_bytes(self) -> usize {
        self.max_frame_bytes
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivationMode {
    OneShot,
    ProcessSession,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Frame {
    Activate {
        request_digest: String,
        mode: ActivationMode,
        argv: Vec<String>,
        working_directory: String,
        environment: BTreeMap<String, String>,
        max_output_bytes: u64,
        ttl_ms: Option<u64>,
        stdin: Vec<u8>,
    },
    Ready {
        pid: u32,
        executable_identity: String,
    },
    Exchange {
        exchange_id: u64,
        timeout_ms: u64,
        payload: Vec<u8>,
    },
    Stdout {
        exchange_id: Option<u64>,
        payload: Vec<u8>,
    },
    Stderr {
        exchange_id: Option<u64>,
        payload: Vec<u8>,
    },
    ReplyEnd {
        exchange_id: u64,
        truncated: bool,
    },
    Exit {
        code: i32,
    },
    Terminate,
    ProtocolError {
        code: String,
    },
}

impl fmt::Debug for Frame {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Activate {
                request_digest,
                mode,
                argv,
                working_directory,
                environment,
                max_output_bytes,
                ttl_ms,
                stdin,
            } => formatter
                .debug_struct("Activate")
                .field("request_digest", request_digest)
                .field("mode", mode)
                .field("argv", argv)
                .field("working_directory", working_directory)
                .field("environment_names", &environment.keys().collect::<Vec<_>>())
                .field("max_output_bytes", max_output_bytes)
                .field("ttl_ms", ttl_ms)
                .field("stdin_bytes", &stdin.len())
                .finish(),
            Self::Ready {
                pid,
                executable_identity,
            } => formatter
                .debug_struct("Ready")
                .field("pid", pid)
                .field("executable_identity", executable_identity)
                .finish(),
            Self::Exchange {
                exchange_id,
                timeout_ms,
                payload,
            } => formatter
                .debug_struct("Exchange")
                .field("exchange_id", exchange_id)
                .field("timeout_ms", timeout_ms)
                .field("payload_bytes", &payload.len())
                .finish(),
            Self::Stdout {
                exchange_id,
                payload,
            } => formatter
                .debug_struct("Stdout")
                .field("exchange_id", exchange_id)
                .field("payload_bytes", &payload.len())
                .finish(),
            Self::Stderr {
                exchange_id,
                payload,
            } => formatter
                .debug_struct("Stderr")
                .field("exchange_id", exchange_id)
                .field("payload_bytes", &payload.len())
                .finish(),
            Self::ReplyEnd {
                exchange_id,
                truncated,
            } => formatter
                .debug_struct("ReplyEnd")
                .field("exchange_id", exchange_id)
                .field("truncated", truncated)
                .finish(),
            Self::Exit { code } => formatter.debug_struct("Exit").field("code", code).finish(),
            Self::Terminate => formatter.write_str("Terminate"),
            Self::ProtocolError { code } => formatter
                .debug_struct("ProtocolError")
                .field("code", code)
                .finish(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum FrameHeader {
    ActivateV1 {
        request_digest: String,
        payload_digest: String,
        mode: ActivationMode,
        argv: Vec<String>,
        working_directory: String,
        environment: BTreeMap<String, String>,
        max_output_bytes: u64,
        ttl_ms: Option<u64>,
        payload_bytes: u32,
    },
    ReadyV1 {
        pid: u32,
        executable_identity: String,
    },
    ExchangeV1 {
        exchange_id: u64,
        timeout_ms: u64,
        payload_bytes: u32,
    },
    StdoutV1 {
        exchange_id: Option<u64>,
        payload_bytes: u32,
    },
    StderrV1 {
        exchange_id: Option<u64>,
        payload_bytes: u32,
    },
    ReplyEndV1 {
        exchange_id: u64,
        truncated: bool,
    },
    ExitV1 {
        code: i32,
    },
    TerminateV1,
    ProtocolErrorV1 {
        code: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolViolation {
    InvalidLimits,
    InvalidFrame,
    HeaderLimit,
    PayloadLimit,
    AggregateOutputLimit,
    Truncated,
    InvalidUtf8OrJson,
    ExchangeOrder,
    MissingReplyEnd,
    DuplicateReplyEnd,
    Io,
}

impl fmt::Display for ProtocolViolation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidLimits => "invalid protocol limits",
            Self::InvalidFrame => "invalid protocol frame",
            Self::HeaderLimit => "protocol header limit exceeded",
            Self::PayloadLimit => "protocol payload limit exceeded",
            Self::AggregateOutputLimit => "protocol aggregate output limit exceeded",
            Self::Truncated => "truncated protocol frame",
            Self::InvalidUtf8OrJson => "invalid protocol header",
            Self::ExchangeOrder => "invalid exchange order",
            Self::MissingReplyEnd => "missing reply end",
            Self::DuplicateReplyEnd => "duplicate reply end",
            Self::Io => "protocol I/O failed",
        })
    }
}

impl std::error::Error for ProtocolViolation {}

pub async fn write_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    frame: &Frame,
    limits: ProtocolLimits,
) -> Result<(), ProtocolViolation> {
    validate_frame(frame, limits)?;
    let (header, payload) = frame_parts(frame)?;
    let encoded = serde_json::to_vec(&header).map_err(|_| ProtocolViolation::InvalidFrame)?;
    if encoded.len() > limits.max_header_bytes {
        return Err(ProtocolViolation::HeaderLimit);
    }
    let length = u32::try_from(encoded.len()).map_err(|_| ProtocolViolation::HeaderLimit)?;
    writer
        .write_all(&length.to_be_bytes())
        .await
        .map_err(|_| ProtocolViolation::Io)?;
    writer
        .write_all(&encoded)
        .await
        .map_err(|_| ProtocolViolation::Io)?;
    writer
        .write_all(payload)
        .await
        .map_err(|_| ProtocolViolation::Io)?;
    writer.flush().await.map_err(|_| ProtocolViolation::Io)
}

pub async fn read_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
    limits: ProtocolLimits,
) -> Result<Frame, ProtocolViolation> {
    let mut prefix = [0_u8; 4];
    reader
        .read_exact(&mut prefix)
        .await
        .map_err(|_| ProtocolViolation::Truncated)?;
    let header_len = u32::from_be_bytes(prefix) as usize;
    if header_len == 0 || header_len > limits.max_header_bytes {
        return Err(ProtocolViolation::HeaderLimit);
    }
    let mut header_bytes = vec![0_u8; header_len];
    reader
        .read_exact(&mut header_bytes)
        .await
        .map_err(|_| ProtocolViolation::Truncated)?;
    let header = serde_json::from_slice::<FrameHeader>(&header_bytes)
        .map_err(|_| ProtocolViolation::InvalidUtf8OrJson)?;
    let value = serde_json::from_slice::<serde_json::Value>(&header_bytes)
        .map_err(|_| ProtocolViolation::InvalidUtf8OrJson)?;
    validate_header_keys(&value)?;
    let payload_len = header_payload_len(&header);
    let payload_limit = match &header {
        FrameHeader::ActivateV1 { .. } => limits.max_activation_stdin_bytes,
        _ => limits.max_frame_bytes,
    };
    if payload_len > payload_limit {
        return Err(ProtocolViolation::PayloadLimit);
    }
    let mut payload = vec![0_u8; payload_len];
    reader
        .read_exact(&mut payload)
        .await
        .map_err(|_| ProtocolViolation::Truncated)?;
    validate_payload_digest(&header, &payload)?;
    let frame = assemble_frame(header, payload);
    validate_frame(&frame, limits)?;
    Ok(frame)
}

pub fn activation_request_digest(
    argv: &[String],
    stdin: &[u8],
) -> Result<String, ProtocolViolation> {
    validate_argv(argv)?;
    if stdin.len() > MAX_FRAME_HARD {
        return Err(ProtocolViolation::PayloadLimit);
    }
    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent/sandbox-activation-request/v1\0");
    hasher.update((argv.len() as u32).to_be_bytes());
    for argument in argv {
        hasher.update((argument.len() as u32).to_be_bytes());
        hasher.update(argument.as_bytes());
    }
    hasher.update((stdin.len() as u64).to_be_bytes());
    hasher.update(stdin);
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

fn validate_frame(frame: &Frame, limits: ProtocolLimits) -> Result<(), ProtocolViolation> {
    match frame {
        Frame::Activate {
            request_digest,
            mode,
            argv,
            working_directory,
            environment,
            max_output_bytes,
            ttl_ms,
            stdin,
        } => {
            validate_digest(request_digest)?;
            validate_argv(argv)?;
            if stdin.len() > limits.max_activation_stdin_bytes
                || working_directory.is_empty()
                || !working_directory.starts_with('/')
                || working_directory.contains('\0')
                || !(1..=limits.max_reply_bytes as u64).contains(max_output_bytes)
                || environment.iter().any(|(name, value)| {
                    name.is_empty()
                        || name.len() > 128
                        || name.as_bytes().contains(&0)
                        || value.len() > 4096
                        || value.as_bytes().contains(&0)
                })
                || matches!(mode, ActivationMode::OneShot) && ttl_ms.is_some()
                || matches!(mode, ActivationMode::ProcessSession)
                    && ttl_ms.is_none_or(|ttl| ttl == 0)
            {
                return Err(ProtocolViolation::InvalidFrame);
            }
        }
        Frame::Ready {
            pid,
            executable_identity,
        } if *pid == 0 || executable_identity.is_empty() || executable_identity.len() > 1024 => {
            return Err(ProtocolViolation::InvalidFrame)
        }
        Frame::Exchange {
            exchange_id,
            timeout_ms,
            payload,
        } if *exchange_id == 0 || *timeout_ms == 0 || payload.len() > limits.max_frame_bytes => {
            return Err(ProtocolViolation::InvalidFrame)
        }
        Frame::Stdout { payload, .. } | Frame::Stderr { payload, .. }
            if payload.len() > limits.max_frame_bytes =>
        {
            return Err(ProtocolViolation::PayloadLimit)
        }
        Frame::ReplyEnd { exchange_id, .. } if *exchange_id == 0 => {
            return Err(ProtocolViolation::InvalidFrame)
        }
        Frame::ProtocolError { code } if code.is_empty() || code.len() > 128 => {
            return Err(ProtocolViolation::InvalidFrame)
        }
        _ => {}
    }
    Ok(())
}

fn validate_argv(argv: &[String]) -> Result<(), ProtocolViolation> {
    if argv.is_empty() || argv.len() > MAX_ARGV_COUNT {
        return Err(ProtocolViolation::InvalidFrame);
    }
    let total = argv.iter().try_fold(0usize, |total, argument| {
        if argument.is_empty() || argument.as_bytes().contains(&0) {
            return None;
        }
        total.checked_add(argument.len())
    });
    if total.is_none_or(|total| total > MAX_ARGV_BYTES) {
        return Err(ProtocolViolation::InvalidFrame);
    }
    Ok(())
}

fn validate_digest(value: &str) -> Result<(), ProtocolViolation> {
    let valid = value.strip_prefix("sha256:").is_some_and(|digest| {
        digest.len() == 64
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    });
    if valid {
        Ok(())
    } else {
        Err(ProtocolViolation::InvalidFrame)
    }
}

fn validate_header_keys(value: &serde_json::Value) -> Result<(), ProtocolViolation> {
    let object = value
        .as_object()
        .ok_or(ProtocolViolation::InvalidUtf8OrJson)?;
    let kind = object
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .ok_or(ProtocolViolation::InvalidUtf8OrJson)?;
    let allowed: &[&str] = match kind {
        "activate_v1" => &[
            "kind",
            "request_digest",
            "payload_digest",
            "mode",
            "argv",
            "working_directory",
            "environment",
            "max_output_bytes",
            "ttl_ms",
            "payload_bytes",
        ],
        "ready_v1" => &["kind", "pid", "executable_identity"],
        "exchange_v1" => &["kind", "exchange_id", "timeout_ms", "payload_bytes"],
        "stdout_v1" | "stderr_v1" => &["kind", "exchange_id", "payload_bytes"],
        "reply_end_v1" => &["kind", "exchange_id", "truncated"],
        "exit_v1" => &["kind", "code"],
        "terminate_v1" => &["kind"],
        "protocol_error_v1" => &["kind", "code"],
        _ => return Err(ProtocolViolation::InvalidUtf8OrJson),
    };
    if object.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(ProtocolViolation::InvalidUtf8OrJson);
    }
    Ok(())
}

fn frame_parts(frame: &Frame) -> Result<(FrameHeader, &[u8]), ProtocolViolation> {
    let empty = &[][..];
    Ok(match frame {
        Frame::Activate {
            request_digest,
            mode,
            argv,
            working_directory,
            environment,
            max_output_bytes,
            ttl_ms,
            stdin,
        } => (
            FrameHeader::ActivateV1 {
                request_digest: request_digest.clone(),
                payload_digest: activation_request_digest(argv, stdin)?,
                mode: *mode,
                argv: argv.clone(),
                working_directory: working_directory.clone(),
                environment: environment.clone(),
                max_output_bytes: *max_output_bytes,
                ttl_ms: *ttl_ms,
                payload_bytes: u32::try_from(stdin.len())
                    .map_err(|_| ProtocolViolation::PayloadLimit)?,
            },
            stdin,
        ),
        Frame::Ready {
            pid,
            executable_identity,
        } => (
            FrameHeader::ReadyV1 {
                pid: *pid,
                executable_identity: executable_identity.clone(),
            },
            empty,
        ),
        Frame::Exchange {
            exchange_id,
            timeout_ms,
            payload,
        } => (
            FrameHeader::ExchangeV1 {
                exchange_id: *exchange_id,
                timeout_ms: *timeout_ms,
                payload_bytes: u32::try_from(payload.len())
                    .map_err(|_| ProtocolViolation::PayloadLimit)?,
            },
            payload,
        ),
        Frame::Stdout {
            exchange_id,
            payload,
        } => (
            FrameHeader::StdoutV1 {
                exchange_id: *exchange_id,
                payload_bytes: u32::try_from(payload.len())
                    .map_err(|_| ProtocolViolation::PayloadLimit)?,
            },
            payload,
        ),
        Frame::Stderr {
            exchange_id,
            payload,
        } => (
            FrameHeader::StderrV1 {
                exchange_id: *exchange_id,
                payload_bytes: u32::try_from(payload.len())
                    .map_err(|_| ProtocolViolation::PayloadLimit)?,
            },
            payload,
        ),
        Frame::ReplyEnd {
            exchange_id,
            truncated,
        } => (
            FrameHeader::ReplyEndV1 {
                exchange_id: *exchange_id,
                truncated: *truncated,
            },
            empty,
        ),
        Frame::Exit { code } => (FrameHeader::ExitV1 { code: *code }, empty),
        Frame::Terminate => (FrameHeader::TerminateV1, empty),
        Frame::ProtocolError { code } => {
            (FrameHeader::ProtocolErrorV1 { code: code.clone() }, empty)
        }
    })
}

fn header_payload_len(header: &FrameHeader) -> usize {
    match header {
        FrameHeader::ActivateV1 { payload_bytes, .. }
        | FrameHeader::ExchangeV1 { payload_bytes, .. }
        | FrameHeader::StdoutV1 { payload_bytes, .. }
        | FrameHeader::StderrV1 { payload_bytes, .. } => *payload_bytes as usize,
        _ => 0,
    }
}

fn assemble_frame(header: FrameHeader, payload: Vec<u8>) -> Frame {
    match header {
        FrameHeader::ActivateV1 {
            request_digest,
            payload_digest: _,
            mode,
            argv,
            working_directory,
            environment,
            max_output_bytes,
            ttl_ms,
            ..
        } => Frame::Activate {
            request_digest,
            mode,
            argv,
            working_directory,
            environment,
            max_output_bytes,
            ttl_ms,
            stdin: payload,
        },
        FrameHeader::ReadyV1 {
            pid,
            executable_identity,
        } => Frame::Ready {
            pid,
            executable_identity,
        },
        FrameHeader::ExchangeV1 {
            exchange_id,
            timeout_ms,
            ..
        } => Frame::Exchange {
            exchange_id,
            timeout_ms,
            payload,
        },
        FrameHeader::StdoutV1 { exchange_id, .. } => Frame::Stdout {
            exchange_id,
            payload,
        },
        FrameHeader::StderrV1 { exchange_id, .. } => Frame::Stderr {
            exchange_id,
            payload,
        },
        FrameHeader::ReplyEndV1 {
            exchange_id,
            truncated,
        } => Frame::ReplyEnd {
            exchange_id,
            truncated,
        },
        FrameHeader::ExitV1 { code } => Frame::Exit { code },
        FrameHeader::TerminateV1 => Frame::Terminate,
        FrameHeader::ProtocolErrorV1 { code } => Frame::ProtocolError { code },
    }
}

fn validate_payload_digest(header: &FrameHeader, payload: &[u8]) -> Result<(), ProtocolViolation> {
    if let FrameHeader::ActivateV1 {
        payload_digest,
        argv,
        ..
    } = header
    {
        validate_digest(payload_digest)?;
        if activation_request_digest(argv, payload)? != *payload_digest {
            return Err(ProtocolViolation::InvalidFrame);
        }
    }
    Ok(())
}

#[derive(Debug)]
pub struct SessionReplyTracker {
    max_bytes: usize,
    last_exchange_id: u64,
    active_exchange_id: Option<u64>,
    reply_bytes: usize,
    reply_ended: bool,
    unsolicited: Vec<u8>,
}

impl SessionReplyTracker {
    pub fn new(max_bytes: usize) -> Result<Self, ProtocolViolation> {
        if !(1..=MAX_REPLY_HARD).contains(&max_bytes) {
            return Err(ProtocolViolation::InvalidLimits);
        }
        Ok(Self {
            max_bytes,
            last_exchange_id: 0,
            active_exchange_id: None,
            reply_bytes: 0,
            reply_ended: false,
            unsolicited: Vec::new(),
        })
    }
    pub fn begin(&mut self, exchange_id: u64) -> Result<(), ProtocolViolation> {
        if exchange_id == 0
            || exchange_id <= self.last_exchange_id
            || self.active_exchange_id.is_some() && !self.reply_ended
        {
            return Err(ProtocolViolation::ExchangeOrder);
        }
        self.last_exchange_id = exchange_id;
        self.active_exchange_id = Some(exchange_id);
        self.reply_bytes = 0;
        self.reply_ended = false;
        Ok(())
    }
    pub fn accept(&mut self, frame: &Frame) -> Result<(), ProtocolViolation> {
        match frame {
            Frame::Stdout {
                exchange_id: None,
                payload,
            }
            | Frame::Stderr {
                exchange_id: None,
                payload,
            } => {
                let new_len = self
                    .unsolicited
                    .len()
                    .checked_add(payload.len())
                    .ok_or(ProtocolViolation::AggregateOutputLimit)?;
                if new_len > self.max_bytes {
                    return Err(ProtocolViolation::AggregateOutputLimit);
                }
                self.unsolicited.extend_from_slice(payload);
            }
            Frame::Stdout {
                exchange_id: Some(exchange_id),
                payload,
            }
            | Frame::Stderr {
                exchange_id: Some(exchange_id),
                payload,
            } => {
                if self.reply_ended || self.active_exchange_id != Some(*exchange_id) {
                    return Err(ProtocolViolation::ExchangeOrder);
                }
                self.reply_bytes = self
                    .reply_bytes
                    .checked_add(payload.len())
                    .ok_or(ProtocolViolation::AggregateOutputLimit)?;
                if self.reply_bytes > self.max_bytes {
                    return Err(ProtocolViolation::AggregateOutputLimit);
                }
            }
            Frame::ReplyEnd { exchange_id, .. } => {
                if self.reply_ended {
                    return Err(ProtocolViolation::DuplicateReplyEnd);
                }
                if self.active_exchange_id != Some(*exchange_id) {
                    return Err(ProtocolViolation::ExchangeOrder);
                }
                self.reply_ended = true;
            }
            _ => return Err(ProtocolViolation::InvalidFrame),
        }
        Ok(())
    }
    pub fn finish(&self) -> Result<(), ProtocolViolation> {
        if self.reply_ended {
            Ok(())
        } else {
            Err(ProtocolViolation::MissingReplyEnd)
        }
    }
    pub const fn is_complete(&self) -> bool {
        self.reply_ended
    }
    pub fn take_unsolicited(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.unsolicited)
    }
}
