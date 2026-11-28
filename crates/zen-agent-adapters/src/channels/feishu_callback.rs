use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use anyhow::{anyhow, ensure, Context, Result};
use async_trait::async_trait;
use base64::Engine;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    FeishuCallbackEvidence, FeishuCallbackHandlerDisposition, FeishuCallbackNormalizedTextEvent,
    FeishuCallbackReceipt, FeishuCallbackReceiptId, FeishuChannelReadinessState,
    FeishuChannelReasonCode,
};
use zen_agent_ports::{
    FeishuCallbackHeaders, FeishuCallbackVerificationRequest, FeishuCallbackVerificationResult,
    FeishuCallbackVerifierPort,
};

type Aes256CbcDec = cbc::Decryptor<aes::Aes256>;
type Aes256CbcEnc = cbc::Encryptor<aes::Aes256>;

#[async_trait]
pub trait FeishuCallbackSecretResolverPort: Clone + Send + Sync + 'static {
    async fn resolve_secret(&self, credential_ref: &str) -> Result<String>;
}

#[derive(Debug, Clone, Default)]
pub struct StaticFeishuCallbackSecretResolver {
    secrets: BTreeMap<String, String>,
}

impl StaticFeishuCallbackSecretResolver {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_secret(
        mut self,
        credential_ref: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        self.secrets.insert(credential_ref.into(), value.into());
        self
    }
}

#[async_trait]
impl FeishuCallbackSecretResolverPort for StaticFeishuCallbackSecretResolver {
    async fn resolve_secret(&self, credential_ref: &str) -> Result<String> {
        self.secrets
            .get(credential_ref)
            .cloned()
            .ok_or_else(|| anyhow!("credential secret unavailable"))
    }
}

#[derive(Debug, Clone)]
pub struct FeishuCallbackVerifier<R> {
    secret_resolver: R,
}

impl<R> FeishuCallbackVerifier<R>
where
    R: FeishuCallbackSecretResolverPort,
{
    pub fn new(secret_resolver: R) -> Self {
        Self { secret_resolver }
    }
}

impl<R> FeishuCallbackVerifier<R> {
    pub fn signature_for_test(
        timestamp: &str,
        nonce: &str,
        encrypt_key: &str,
        raw_body: &[u8],
    ) -> String {
        signature(timestamp, nonce, encrypt_key, raw_body)
    }

    pub fn encrypt_payload_for_test(encrypt_key: &str, plaintext: &str) -> Result<String> {
        let key = aes_key(encrypt_key);
        let iv = [7_u8; 16];
        let ciphertext = Aes256CbcEnc::new((&key).into(), (&iv).into())
            .encrypt_padded_vec_mut::<Pkcs7>(plaintext.as_bytes());
        let mut encrypted = iv.to_vec();
        encrypted.extend(ciphertext);
        Ok(base64::engine::general_purpose::STANDARD.encode(encrypted))
    }
}

#[async_trait]
impl<R> FeishuCallbackVerifierPort for FeishuCallbackVerifier<R>
where
    R: FeishuCallbackSecretResolverPort,
{
    async fn verify_and_normalize(
        &self,
        request: FeishuCallbackVerificationRequest,
    ) -> Result<FeishuCallbackVerificationResult> {
        let payload_hash_summary = sha256_summary(&request.raw_body);
        let verification_token = self
            .secret_resolver
            .resolve_secret(&request.config.verification_token_ref)
            .await
            .map_err(|_| anyhow!("credential secret unavailable"))?;
        let encrypt_key = if request.config.encrypted_callback_enabled {
            Some(
                self.secret_resolver
                    .resolve_secret(
                        request
                            .config
                            .encrypt_key_ref
                            .as_deref()
                            .ok_or_else(|| anyhow!("encrypt key ref missing"))?,
                    )
                    .await?,
            )
        } else {
            None
        };

        if let Some(key) = encrypt_key.as_deref() {
            if !valid_signature(&request.headers, key, &request.raw_body) {
                return Ok(rejected(
                    &request,
                    FeishuChannelReasonCode::CallbackSignatureRejected,
                    if has_signature_headers(&request.headers) {
                        "signature rejected"
                    } else {
                        "signature required"
                    },
                    "evt:***unknown",
                    payload_hash_summary,
                ));
            }
            let timestamp = request
                .headers
                .timestamp
                .as_deref()
                .and_then(|value| value.parse::<i64>().ok());
            let clock_ok = timestamp.is_some_and(|ts| {
                (i128::from(ts) - i128::from(request.received_at.unix_timestamp())).abs() <= 300
            });
            if !clock_ok {
                return Ok(rejected(
                    &request,
                    FeishuChannelReasonCode::CallbackInvalid,
                    "timestamp rejected",
                    "evt:***unknown",
                    payload_hash_summary,
                ));
            }
        }

        let parsed_raw: Value = serde_json::from_slice(&request.raw_body).unwrap_or(Value::Null);
        let payload = if let Some(key) = encrypt_key.as_deref() {
            let encrypted = parsed_raw
                .get("encrypt")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("encrypted callback missing encrypt field"));
            match encrypted.and_then(|value| decrypt_payload(key, value)) {
                Ok(decrypted) => {
                    serde_json::from_str(&decrypted).context("decrypted callback json")?
                }
                Err(_) => {
                    return Ok(rejected(
                        &request,
                        FeishuChannelReasonCode::CallbackDecryptFailed,
                        "decrypt failed",
                        "evt:***unknown",
                        payload_hash_summary,
                    ));
                }
            }
        } else {
            parsed_raw
        };

        if is_challenge(&payload) {
            if !token_matches(&payload, &verification_token) {
                return Ok(rejected(
                    &request,
                    FeishuChannelReasonCode::CallbackInvalid,
                    "invalid callback token",
                    "evt:***challenge",
                    payload_hash_summary,
                ));
            }
            let challenge = required_path_str(&payload, &["challenge"])?;
            return Ok(result(
                FeishuCallbackHandlerDisposition::Challenge { challenge },
                evidence(
                    &request,
                    FeishuChannelReadinessState::Ready,
                    FeishuChannelReasonCode::ConfigReady,
                    "evt:***challenge",
                    payload_hash_summary,
                    Some("challenge accepted"),
                ),
                None,
            ));
        }

        if !request.config.encrypted_callback_enabled
            && !token_matches(&payload, &verification_token)
        {
            return Ok(rejected(
                &request,
                FeishuChannelReasonCode::CallbackInvalid,
                "invalid callback token",
                event_summary_from_payload(&payload),
                payload_hash_summary,
            ));
        }

        if encrypt_key.is_some()
            && (request.config.app_id.is_none() || request.config.tenant_key.is_none())
        {
            return Ok(rejected(
                &request,
                FeishuChannelReasonCode::CallbackInvalid,
                "scope config incomplete for encrypted callback",
                event_summary_from_payload(&payload),
                payload_hash_summary,
            ));
        }

        if let (Some(expected_app), Some(expected_tenant)) =
            (&request.config.app_id, &request.config.tenant_key)
        {
            let app = required_path_str(&payload, &["header", "app_id"]).unwrap_or_default();
            let tenant = required_path_str(&payload, &["header", "tenant_key"]).unwrap_or_default();
            let timestamp = request
                .headers
                .timestamp
                .as_deref()
                .and_then(|value| value.parse::<i64>().ok());
            let signature_ok = encrypt_key
                .as_ref()
                .is_none_or(|key| valid_signature(&request.headers, key, &request.raw_body));
            let clock_ok = timestamp.is_none_or(|ts| {
                (i128::from(ts) - i128::from(request.received_at.unix_timestamp())).abs() <= 300
            });
            if &app != expected_app
                || &tenant != expected_tenant
                || !signature_ok
                || !clock_ok
                || (encrypt_key.is_some() && timestamp.is_none())
            {
                return Ok(rejected(
                    &request,
                    FeishuChannelReasonCode::CallbackInvalid,
                    "scope rejected",
                    event_summary_from_payload(&payload),
                    payload_hash_summary,
                ));
            }
        }

        let event_type = required_path_str(&payload, &["header", "event_type"])
            .or_else(|_| required_path_str(&payload, &["type"]))
            .unwrap_or_default();
        if event_type == "card.action.trigger" {
            return Ok(
                match normalize_card_action(
                    &request,
                    &payload,
                    &verification_token,
                    encrypt_key.as_deref(),
                    &payload_hash_summary,
                ) {
                    Ok((event, receipt)) => result(
                        FeishuCallbackHandlerDisposition::AcceptedApproval(event),
                        evidence(
                            &request,
                            FeishuChannelReadinessState::Ready,
                            FeishuChannelReasonCode::ConfigReady,
                            event_summary_from_payload(&payload),
                            payload_hash_summary,
                            Some("approval action accepted"),
                        ),
                        Some(receipt),
                    ),
                    Err(_) => rejected(
                        &request,
                        FeishuChannelReasonCode::CallbackInvalid,
                        "invalid approval callback",
                        event_summary_from_payload(&payload),
                        payload_hash_summary,
                    ),
                },
            );
        }
        if event_type != "im.message.receive_v1" {
            return Ok(skipped(
                &request,
                "unsupported callback event",
                payload,
                payload_hash_summary,
            ));
        }

        let message_type = required_path_str(&payload, &["event", "message", "message_type"])?;
        if message_type != "text" {
            return Ok(skipped(
                &request,
                "unsupported message type",
                payload,
                payload_hash_summary,
            ));
        }

        let event_id = required_path_str(&payload, &["header", "event_id"])?;
        let message_id = required_path_str(&payload, &["event", "message", "message_id"])?;
        let chat_id = required_path_str(&payload, &["event", "message", "chat_id"])?;
        let sender_id = required_path_str(&payload, &["event", "sender", "sender_id", "open_id"])?;
        let tenant_key = required_path_str(&payload, &["header", "tenant_key"]).unwrap_or_default();
        let create_time = required_path_str(&payload, &["event", "message", "create_time"])?;
        let content = required_path_str(&payload, &["event", "message", "content"])?;
        let text = serde_json::from_str::<Value>(&content)
            .ok()
            .and_then(|value| {
                value
                    .get("text")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
            })
            .unwrap_or(content);
        let event_timestamp = timestamp_millis(&create_time).unwrap_or(request.received_at);
        if request.config.app_id.is_some() {
            let chat_type =
                required_path_str(&payload, &["event", "message", "chat_type"]).unwrap_or_default();
            if timestamp_millis(&create_time).is_none()
                || (event_timestamp - request.received_at)
                    .whole_seconds()
                    .abs()
                    > 300
                || !request.config.allowed_chat_types.contains(&chat_type)
            {
                return Ok(rejected(
                    &request,
                    FeishuChannelReasonCode::CallbackInvalid,
                    "event rejected",
                    event_summary_from_payload(&payload),
                    payload_hash_summary,
                ));
            }
        }
        let event_id_summary = short_summary("evt", &event_id);
        let message_id_summary = short_summary("msg", &message_id);

        let normalized = FeishuCallbackNormalizedTextEvent {
            app_id: required_path_str(&payload, &["header", "app_id"]).unwrap_or_default(),
            tenant_key: tenant_key.clone(),
            event_id_summary: event_id_summary.clone(),
            message_id: message_id.clone(),
            chat_id,
            sender_id,
            tenant_key_summary: short_summary("tenant", &tenant_key),
            text,
            event_timestamp,
            payload_hash_summary: payload_hash_summary.clone(),
        };
        normalized.validate()?;

        let receipt = FeishuCallbackReceipt {
            receipt_id: FeishuCallbackReceiptId(Uuid::new_v4()),
            adapter_id: request.adapter_id.clone(),
            event_id_dedupe_key: sha256_key(event_id.as_bytes()),
            message_id_dedupe_key: sha256_key(message_id.as_bytes()),
            event_id_summary: event_id_summary.clone(),
            message_id_summary,
            payload_hash_summary: payload_hash_summary.clone(),
            reason_code: FeishuChannelReasonCode::ConfigReady,
            redaction_marker: "redacted:feishu-callback:v1".to_owned(),
            observed_at: request.received_at,
        };
        receipt.validate()?;

        Ok(result(
            FeishuCallbackHandlerDisposition::AcceptedText(normalized),
            evidence(
                &request,
                FeishuChannelReadinessState::Ready,
                FeishuChannelReasonCode::ConfigReady,
                event_id_summary,
                payload_hash_summary,
                Some("text event accepted"),
            ),
            Some(receipt),
        ))
    }
}

fn normalize_card_action(
    request: &FeishuCallbackVerificationRequest,
    payload: &Value,
    token: &str,
    encrypt_key: Option<&str>,
    payload_hash: &str,
) -> Result<(
    zen_agent_domain::FeishuCallbackNormalizedCardAction,
    FeishuCallbackReceipt,
)> {
    ensure!(
        payload.get("schema").and_then(Value::as_str) == Some("2.0")
            && payload
                .pointer("/header/token")
                .and_then(Value::as_str)
                .is_some_and(|value| constant_time_eq_bytes(value.as_bytes(), token.as_bytes())),
        "approval.card.invalid_envelope"
    );
    let app = required_path_str(payload, &["header", "app_id"])?;
    let tenant = required_path_str(payload, &["header", "tenant_key"])?;
    ensure!(
        request.config.app_id.as_deref() == Some(app.as_str())
            && request.config.tenant_key.as_deref() == Some(tenant.as_str())
            && required_path_str(payload, &["event", "operator", "tenant_key"])? == tenant,
        "approval.card.scope_mismatch"
    );
    if let Some(key) = encrypt_key {
        ensure!(
            [
                &request.headers.timestamp,
                &request.headers.nonce,
                &request.headers.signature
            ]
            .iter()
            .all(|value| value.as_ref().is_some_and(|text| !text.is_empty()))
                && valid_signature(&request.headers, key, &request.raw_body),
            "approval.card.signature_required"
        );
    }
    let micros: i128 = required_path_str(payload, &["header", "create_time"])?.parse()?;
    let event_timestamp = OffsetDateTime::from_unix_timestamp_nanos(
        micros
            .checked_mul(1000)
            .ok_or_else(|| anyhow!("approval.card.invalid_timestamp"))?,
    )?;
    ensure!(
        (event_timestamp - request.received_at)
            .whole_seconds()
            .abs()
            <= 300,
        "approval.card.expired_event"
    );
    ensure!(
        required_path_str(payload, &["event", "action", "tag"])? == "button",
        "approval.card.invalid_component"
    );
    let action: zen_agent_domain::ApprovalCardActionValue = serde_json::from_value(
        payload
            .pointer("/event/action/value")
            .cloned()
            .ok_or_else(|| anyhow!("approval.card.action_missing"))?,
    )?;
    action.validate()?;
    // Official v2 component examples include both envelope locations. If both
    // are present they must agree; neither can replace the persisted message binding.
    let nested = payload
        .pointer("/event/context/open_message_id")
        .and_then(Value::as_str);
    let outer = payload
        .pointer("/context/open_message_id")
        .and_then(Value::as_str);
    ensure!(
        nested.is_none() || outer.is_none() || nested == outer,
        "approval.card.ambiguous_message"
    );
    let message = nested
        .or(outer)
        .filter(|s| !s.is_empty() && s.len() <= 512)
        .ok_or_else(|| anyhow!("approval.card.message_missing"))?;
    let event_id = required_path_str(payload, &["header", "event_id"])?;
    let event = zen_agent_domain::FeishuCallbackNormalizedCardAction {
        app_id: app,
        tenant_key: tenant,
        event_id_summary: short_summary("evt", &event_id),
        operator_open_id: required_path_str(payload, &["event", "operator", "open_id"])?,
        open_message_id: message.to_owned(),
        action,
        event_timestamp,
        payload_hash_summary: payload_hash.to_owned(),
    };
    event.validate()?;
    let receipt = FeishuCallbackReceipt {
        receipt_id: FeishuCallbackReceiptId(Uuid::new_v4()),
        adapter_id: request.adapter_id.clone(),
        event_id_dedupe_key: sha256_key(event_id.as_bytes()),
        // Different clicks on one card are different deliveries, unlike text messages.
        message_id_dedupe_key: sha256_key(&serde_json::to_vec(&(event_id, message))?),
        event_id_summary: event.event_id_summary.clone(),
        message_id_summary: short_summary("msg", message),
        payload_hash_summary: payload_hash.to_owned(),
        reason_code: FeishuChannelReasonCode::ConfigReady,
        redaction_marker: "redacted:feishu-callback:v1".into(),
        observed_at: request.received_at,
    };
    receipt.validate()?;
    Ok((event, receipt))
}

fn result(
    disposition: FeishuCallbackHandlerDisposition,
    evidence: FeishuCallbackEvidence,
    receipt: Option<FeishuCallbackReceipt>,
) -> FeishuCallbackVerificationResult {
    FeishuCallbackVerificationResult {
        disposition,
        evidence,
        receipt,
    }
}

fn rejected(
    request: &FeishuCallbackVerificationRequest,
    reason_code: FeishuChannelReasonCode,
    message: &str,
    event_id_summary: impl Into<String>,
    payload_hash_summary: String,
) -> FeishuCallbackVerificationResult {
    result(
        FeishuCallbackHandlerDisposition::Rejected {
            reason_code,
            message: message.to_owned(),
        },
        evidence(
            request,
            FeishuChannelReadinessState::Blocked,
            reason_code,
            event_id_summary,
            payload_hash_summary,
            Some(message),
        ),
        None,
    )
}

fn skipped(
    request: &FeishuCallbackVerificationRequest,
    message: &str,
    payload: Value,
    payload_hash_summary: String,
) -> FeishuCallbackVerificationResult {
    result(
        FeishuCallbackHandlerDisposition::Skipped {
            reason_code: FeishuChannelReasonCode::CallbackInvalid,
            message: message.to_owned(),
        },
        evidence(
            request,
            FeishuChannelReadinessState::Warning,
            FeishuChannelReasonCode::CallbackInvalid,
            event_summary_from_payload(&payload),
            payload_hash_summary,
            Some(message),
        ),
        None,
    )
}

fn evidence(
    request: &FeishuCallbackVerificationRequest,
    state: FeishuChannelReadinessState,
    reason_code: FeishuChannelReasonCode,
    event_id_summary: impl Into<String>,
    payload_hash_summary: String,
    message: Option<&str>,
) -> FeishuCallbackEvidence {
    FeishuCallbackEvidence {
        evidence_id: Uuid::new_v4().to_string(),
        adapter_id: request.adapter_id.clone(),
        state,
        reason_code,
        event_id_summary: event_id_summary.into(),
        payload_hash_summary,
        redaction_marker: "redacted:feishu-callback:v1".to_owned(),
        message: message.map(ToOwned::to_owned),
        observed_at: request.received_at,
    }
}

fn is_challenge(payload: &Value) -> bool {
    payload
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|value| value == "url_verification")
        || payload.get("challenge").is_some()
}

fn token_matches(payload: &Value, expected: &str) -> bool {
    let token = payload
        .get("token")
        .or_else(|| payload.pointer("/header/token"))
        .and_then(Value::as_str);
    token.is_some_and(|value| constant_time_eq_bytes(value.as_bytes(), expected.as_bytes()))
}

fn required_path_str(payload: &Value, path: &[&str]) -> Result<String> {
    let pointer = format!("/{}", path.join("/"));
    payload
        .pointer(&pointer)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| anyhow!("Feishu callback missing {}", path.join(".")))
}

fn event_summary_from_payload(payload: &Value) -> String {
    payload
        .pointer("/header/event_id")
        .and_then(Value::as_str)
        .map(|value| short_summary("evt", value))
        .unwrap_or_else(|| "evt:***unknown".to_owned())
}

fn short_summary(prefix: &str, value: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    let hex = hex_lower(hasher.finalize().as_slice());
    format!("{prefix}:***{}", &hex[..8])
}

fn sha256_summary(raw: &[u8]) -> String {
    sha256_key(raw)
}

fn sha256_key(raw: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw);
    format!("sha256:{}", hex_lower(hasher.finalize().as_slice()))
}

fn signature(timestamp: &str, nonce: &str, encrypt_key: &str, raw_body: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(timestamp.as_bytes());
    hasher.update(nonce.as_bytes());
    hasher.update(encrypt_key.as_bytes());
    hasher.update(raw_body);
    hex_lower(hasher.finalize().as_slice())
}

fn valid_signature(headers: &FeishuCallbackHeaders, encrypt_key: &str, raw_body: &[u8]) -> bool {
    let (Some(timestamp), Some(nonce), Some(expected)) = (
        headers.timestamp.as_deref(),
        headers.nonce.as_deref(),
        headers.signature.as_deref(),
    ) else {
        return false;
    };
    let computed = signature(timestamp, nonce, encrypt_key, raw_body);
    constant_time_eq_ascii_ignore_case(computed.as_bytes(), expected.as_bytes())
}

fn constant_time_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() ^ b.len()) as u64;
    let max_len = a.len().max(b.len());
    for i in 0..max_len {
        let x = if i < a.len() { a[i] } else { 0 };
        let y = if i < b.len() { b[i] } else { 0 };
        diff |= u64::from(x ^ y);
    }
    diff == 0
}

fn constant_time_eq_ascii_ignore_case(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() ^ b.len()) as u64;
    let max_len = a.len().max(b.len());
    for i in 0..max_len {
        let x = if i < a.len() {
            a[i].to_ascii_lowercase()
        } else {
            0
        };
        let y = if i < b.len() {
            b[i].to_ascii_lowercase()
        } else {
            0
        };
        diff |= u64::from(x ^ y);
    }
    diff == 0
}

fn has_signature_headers(headers: &FeishuCallbackHeaders) -> bool {
    headers.timestamp.is_some() || headers.nonce.is_some() || headers.signature.is_some()
}

fn decrypt_payload(encrypt_key: &str, encrypted: &str) -> Result<String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encrypted)
        .context("base64 decode failed")?;
    ensure!(bytes.len() > 16, "encrypted payload too short");
    let (iv, ciphertext) = bytes.split_at(16);
    let key = aes_key(encrypt_key);
    let decrypted = Aes256CbcDec::new((&key).into(), iv.into())
        .decrypt_padded_vec_mut::<Pkcs7>(ciphertext)
        .map_err(|_| anyhow!("aes decrypt failed"))?;
    String::from_utf8(decrypted).context("decrypted callback is not utf8")
}

fn aes_key(encrypt_key: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(encrypt_key.as_bytes());
    hasher.finalize().into()
}

fn timestamp_millis(value: &str) -> Option<OffsetDateTime> {
    let millis = value.parse::<i64>().ok()?;
    OffsetDateTime::from_unix_timestamp(millis / 1000).ok()
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[async_trait]
impl FeishuCallbackSecretResolverPort for super::feishu::EnvFeishuOutboundSecretResolver {
    async fn resolve_secret(&self, credential_ref: &str) -> Result<String> {
        let key = credential_ref
            .strip_prefix("env:")
            .filter(|key| !key.is_empty())
            .ok_or_else(|| anyhow!("credential secret unavailable"))?;
        std::env::var(key)
            .ok()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| anyhow!("credential secret unavailable"))
    }
}
