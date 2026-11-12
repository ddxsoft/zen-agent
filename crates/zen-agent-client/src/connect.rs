use crate::error::{redact_sensitive, validate_endpoint, ClientError};
use std::{
    collections::VecDeque,
    sync::{Mutex, OnceLock},
    time::Duration,
};
use tonic::transport::Channel;

const CHANNEL_CACHE_CAPACITY: usize = 32;
type CachedChannel = (tokio::runtime::Id, String, TransportPolicy, Channel, bool);
static CHANNELS: OnceLock<Mutex<VecDeque<CachedChannel>>> = OnceLock::new();

fn cached_channel(
    endpoint: &str,
    policy: TransportPolicy,
    connected_only: bool,
) -> Option<Channel> {
    let runtime = tokio::runtime::Handle::current().id();
    let mut channels = CHANNELS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let index = channels.iter().position(|(id, url, p, _, connected)| {
        *id == runtime && url == endpoint && *p == policy && (!connected_only || *connected)
    })?;
    let entry = channels.remove(index)?;
    let channel = entry.3.clone();
    channels.push_back(entry);
    Some(channel)
}

fn cache_channel(
    endpoint: &str,
    policy: TransportPolicy,
    channel: Channel,
    connected: bool,
) -> Channel {
    let runtime = tokio::runtime::Handle::current().id();
    let mut channels = CHANNELS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(index) = channels
        .iter()
        .position(|(id, url, p, _, _)| *id == runtime && url == endpoint && *p == policy)
    {
        if !connected || channels[index].4 {
            return channels[index].3.clone();
        }
        channels.remove(index);
    }
    if channels.len() >= CHANNEL_CACHE_CAPACITY {
        channels.pop_front();
    }
    channels.push_back((
        runtime,
        endpoint.to_owned(),
        policy,
        channel.clone(),
        connected,
    ));
    channel
}

fn transport_endpoint(
    endpoint: &str,
    policy: TransportPolicy,
) -> Result<tonic::transport::Endpoint, ClientError> {
    validate_endpoint(endpoint)?;
    let mut transport =
        tonic::transport::Endpoint::from_shared(endpoint.to_owned()).map_err(|_| {
            ClientError::InvalidEndpoint {
                endpoint: endpoint.to_owned(),
                reason: "invalid transport endpoint".into(),
            }
        })?;
    if endpoint.starts_with("https://") {
        transport = transport
            .tls_config(tonic::transport::ClientTlsConfig::new().with_native_roots())
            .map_err(|_| ClientError::InvalidEndpoint {
                endpoint: endpoint.to_owned(),
                reason: "TLS configuration unavailable".into(),
            })?;
    }
    Ok(transport
        .connect_timeout(policy.connect_timeout)
        .timeout(policy.request_timeout))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TransportPolicy {
    pub connect_timeout: std::time::Duration,
    pub request_timeout: std::time::Duration,
}
impl Default for TransportPolicy {
    fn default() -> Self {
        Self {
            connect_timeout: std::time::Duration::from_secs(5),
            request_timeout: std::time::Duration::from_secs(120),
        }
    }
}
pub(crate) async fn raw_connect_channel_with_policy(
    endpoint: &str,
    policy: TransportPolicy,
) -> Result<Channel, ClientError> {
    let transport = transport_endpoint(endpoint, policy)?;
    // A cached lazy channel has not proved reachability. Eager callers preserve connect errors.
    if let Some(channel) = cached_channel(endpoint, policy, true) {
        return Ok(channel);
    }
    let channel = tokio::time::timeout(policy.connect_timeout, transport.connect())
        .await
        .map_err(|_| ClientError::Timeout {
            endpoint: endpoint.to_owned(),
        })?
        .map_err(|_| ClientError::Unreachable {
            endpoint: endpoint.to_owned(),
        })?;
    Ok(cache_channel(endpoint, policy, channel, true))
}

pub async fn connect_channel_with_policy(
    endpoint: &str,
    policy: TransportPolicy,
) -> Result<crate::auth::AuthenticatedChannel, ClientError> {
    let raw = raw_connect_channel_with_policy(endpoint, policy).await?;
    crate::auth::AuthenticatedChannel::new(
        raw,
        endpoint,
        zen_agent_adapters::KeyringProtectedSecretBackend,
    )
}
pub async fn connect_channel(
    endpoint: &str,
) -> Result<crate::auth::AuthenticatedChannel, ClientError> {
    connect_channel_with_policy(endpoint, TransportPolicy::default()).await
}
pub fn connect_channel_lazy(
    endpoint: &str,
) -> Result<crate::auth::AuthenticatedChannel, ClientError> {
    let policy = TransportPolicy::default();
    let transport = transport_endpoint(endpoint, policy)?;
    let raw = cached_channel(endpoint, policy, false)
        .unwrap_or_else(|| cache_channel(endpoint, policy, transport.connect_lazy(), false));
    crate::auth::AuthenticatedChannel::new(
        raw,
        endpoint,
        zen_agent_adapters::KeyringProtectedSecretBackend,
    )
}
pub async fn connect_stream_channel(
    endpoint: &str,
) -> Result<crate::auth::AuthenticatedChannel, ClientError> {
    connect_channel_with_policy(
        endpoint,
        TransportPolicy {
            request_timeout: Duration::from_secs(10),
            ..Default::default()
        },
    )
    .await
}

pub fn map_status(status: tonic::Status) -> ClientError {
    // tonic 0.12 reports its local transport timeout as CANCELLED.
    if status.code() == tonic::Code::Cancelled && status.message() == "Timeout expired" {
        return ClientError::RpcFailed {
            code: "DEADLINE_EXCEEDED".into(),
            message: "request deadline exceeded".into(),
        };
    }
    ClientError::RpcFailed {
        code: match status.code() {
            tonic::Code::Ok => "OK",
            tonic::Code::Cancelled => "CANCELLED",
            tonic::Code::Unknown => "UNKNOWN",
            tonic::Code::InvalidArgument => "INVALID_ARGUMENT",
            tonic::Code::DeadlineExceeded => "DEADLINE_EXCEEDED",
            tonic::Code::NotFound => "NOT_FOUND",
            tonic::Code::AlreadyExists => "ALREADY_EXISTS",
            tonic::Code::PermissionDenied => "PERMISSION_DENIED",
            tonic::Code::ResourceExhausted => "RESOURCE_EXHAUSTED",
            tonic::Code::FailedPrecondition => "FAILED_PRECONDITION",
            tonic::Code::Aborted => "ABORTED",
            tonic::Code::OutOfRange => "OUT_OF_RANGE",
            tonic::Code::Unimplemented => "UNIMPLEMENTED",
            tonic::Code::Internal => "INTERNAL",
            tonic::Code::Unavailable => "UNAVAILABLE",
            tonic::Code::DataLoss => "DATA_LOSS",
            tonic::Code::Unauthenticated => "UNAUTHENTICATED",
        }
        .to_owned(),
        message: if status.code() == tonic::Code::Unauthenticated {
            format!(
                "{}; {}",
                redact_sensitive(status.message()),
                crate::auth::LOGIN_HINT
            )
        } else {
            redact_sensitive(status.message())
        },
    }
}
