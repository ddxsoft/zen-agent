//! Memory-only secret resolution and byte-level redaction for managed fixed programs.

use std::collections::BTreeMap;
use std::fmt;

use anyhow::{anyhow, ensure, Result};
use async_trait::async_trait;
use url::Url;
use zen_agent_ports::SecretResolutionPort;
use zeroize::Zeroizing;

use crate::ProtectedSecretBackend;

pub const PROGRAM_SECRET_ACCOUNT_PREFIX: &str = "program:";
const REDACTED_MARKER: &[u8] = b"[REDACTED]";

/// Formats the backend storage key for a fixed-program logical secret reference.
pub fn program_secret_account_key(secret_ref: &str) -> String {
    format!("{PROGRAM_SECRET_ACCOUNT_PREFIX}{secret_ref}")
}

/// [`SecretResolutionPort`] backed by [`ProtectedSecretBackend`], keeping secrets in [`Zeroizing`].
#[derive(Clone)]
pub struct ProtectedProgramSecretResolver<B: ProtectedSecretBackend> {
    backend: B,
}

impl<B: ProtectedSecretBackend> fmt::Debug for ProtectedProgramSecretResolver<B> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProtectedProgramSecretResolver")
            .field("backend", &"<protected>")
            .finish()
    }
}

impl<B: ProtectedSecretBackend> ProtectedProgramSecretResolver<B> {
    pub fn new(backend: B) -> Self {
        Self { backend }
    }

    pub async fn store_secret(&self, secret_ref: &str, secret: &str) -> Result<()> {
        ensure!(
            is_valid_secret_ref(secret_ref),
            "program.secret_ref_invalid: {secret_ref}"
        );
        ensure!(
            !secret.trim().is_empty() && !secret.chars().any(char::is_control),
            "program secret must be non-empty and control-free"
        );
        self.backend
            .set_secret(&program_secret_account_key(secret_ref), secret)
            .await
    }

    pub async fn delete_secret(&self, secret_ref: &str) -> Result<()> {
        ensure!(
            is_valid_secret_ref(secret_ref),
            "program.secret_ref_invalid: {secret_ref}"
        );
        self.backend
            .delete_secret(&program_secret_account_key(secret_ref))
            .await
    }
}

#[async_trait]
impl<B: ProtectedSecretBackend> SecretResolutionPort for ProtectedProgramSecretResolver<B> {
    async fn resolve_secret(&self, secret_ref: &str) -> Result<Zeroizing<String>> {
        if !is_valid_secret_ref(secret_ref) {
            return Err(anyhow!("program.secret_unavailable: {secret_ref}"));
        }
        let key = program_secret_account_key(secret_ref);
        let value = self
            .backend
            .get_secret(&key)
            .await
            .map_err(|_| anyhow!("program.secret_unavailable: {secret_ref}"))?
            .ok_or_else(|| anyhow!("program.secret_unavailable: {secret_ref}"))?;
        if value.trim().is_empty() {
            return Err(anyhow!("program.secret_unavailable: {secret_ref}"));
        }
        Ok(Zeroizing::new(value))
    }
}

/// Replaces literal secret bytes and proxy URL `userinfo` credentials with `[REDACTED]`.
pub fn redact_sensitive_bytes(
    bytes: &[u8],
    secrets: &[&str],
    env_values: &BTreeMap<String, String>,
) -> (Vec<u8>, usize) {
    if bytes.is_empty() {
        return (bytes.to_vec(), 0);
    }
    let needles = collect_sorted_redaction_needles(secrets, env_values);
    let mut out = Vec::with_capacity(bytes.len());
    let mut pos = 0;
    let mut count = 0;
    while pos < bytes.len() {
        let rest = &bytes[pos..];
        if let Some(matched) = needles
            .iter()
            .find(|needle| rest.starts_with(needle.as_slice()))
        {
            out.extend_from_slice(REDACTED_MARKER);
            count += 1;
            pos += matched.len();
        } else {
            out.push(bytes[pos]);
            pos += 1;
        }
    }
    let (url_redacted, url_count) = zen_agent_domain::redact_presigned_urls_bytes(&out);
    out = url_redacted;
    count += url_count;
    if let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(&out) {
        let mut json_url_count = 0usize;
        if redact_json_url_strings(&mut value, &mut json_url_count, 0) {
            if let Ok(serialized) = serde_json::to_vec(&value) {
                out = serialized;
                count += json_url_count;
            }
        }
    }
    (out, count)
}

fn redact_json_url_strings(
    value: &mut serde_json::Value,
    count: &mut usize,
    depth: usize,
) -> bool {
    match value {
        serde_json::Value::String(text) => {
            let mut changed = false;
            let (redacted, url_count) = zen_agent_domain::redact_presigned_urls(text);
            if url_count > 0 {
                *text = redacted;
                *count += url_count;
                changed = true;
            }
            if depth < 4 {
                let trimmed = text.trim_start();
                if trimmed.starts_with('{') || trimmed.starts_with('[') {
                    if let Ok(mut nested) = serde_json::from_str::<serde_json::Value>(text) {
                        let mut nested_count = 0usize;
                        if redact_json_url_strings(&mut nested, &mut nested_count, depth + 1) {
                            if let Ok(serialized) = serde_json::to_string(&nested) {
                                *text = serialized;
                                *count += nested_count;
                                changed = true;
                            }
                        }
                    }
                }
            }
            changed
        }
        serde_json::Value::Array(items) => {
            let mut changed = false;
            for item in items {
                changed |= redact_json_url_strings(item, count, depth + 1);
            }
            changed
        }
        serde_json::Value::Object(map) => {
            let mut changed = false;
            for item in map.values_mut() {
                changed |= redact_json_url_strings(item, count, depth + 1);
            }
            changed
        }
        _ => false,
    }
}

pub(crate) fn max_redaction_needle_len(
    secrets: &[&str],
    env_values: &BTreeMap<String, String>,
) -> usize {
    collect_sorted_redaction_needles(secrets, env_values)
        .first()
        .map(|needle| needle.len())
        .unwrap_or(0)
}

fn collect_sorted_redaction_needles(
    secrets: &[&str],
    env_values: &BTreeMap<String, String>,
) -> Vec<Zeroizing<Vec<u8>>> {
    let mut needles: Vec<Zeroizing<Vec<u8>>> = Vec::new();
    for secret in secrets {
        if !secret.is_empty() {
            needles.push(Zeroizing::new(secret.as_bytes().to_vec()));
        }
    }
    for (key, value) in env_values {
        if is_proxy_env_name(key) {
            collect_proxy_credential_needles(value, &mut needles);
        } else {
            // v0.30.2: any allowlisted value that carries URL userinfo, or whose
            // variable name still denotes a credential, must be redacted before
            // the output can be offloaded to disk.
            collect_proxy_credential_needles(value, &mut needles);
            if is_credential_env_name(key) && value.len() >= MIN_CREDENTIAL_VALUE_BYTES {
                needles.push(Zeroizing::new(value.as_bytes().to_vec()));
            }
        }
    }
    needles.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.as_slice().cmp(b.as_slice())));
    needles.dedup_by(|a, b| a.as_slice() == b.as_slice());
    needles
}

/// Minimum length before a credential-shaped environment value is redacted
/// verbatim, so short non-secret values cannot mangle ordinary output.
const MIN_CREDENTIAL_VALUE_BYTES: usize = 8;

fn is_credential_env_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.contains("AUTHORIZATION")
        || upper.contains("APIKEY")
        || upper.ends_with("_AUTH")
        || upper.ends_with("_KEY")
        || upper.ends_with("_COOKIE")
        || upper.ends_with("_SESSION")
        || upper.ends_with("_SIGNATURE")
        || upper.ends_with("_BEARER")
        || upper.ends_with("_PAT")
}

fn is_proxy_env_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "HTTP_PROXY" | "HTTPS_PROXY" | "ALL_PROXY" | "FTP_PROXY"
    ) || upper.ends_with("_PROXY")
}

fn collect_proxy_credential_needles(
    value: &str,
    needles: &mut Vec<Zeroizing<Vec<u8>>>,
) {
    if !value.contains("://") || !value.contains('@') {
        return;
    }
    let Ok(parsed) = Url::parse(value) else {
        return;
    };
    if parsed.username().is_empty() && parsed.password().is_none() {
        return;
    }
    if let Some((_, after_scheme)) = value.split_once("://") {
        let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
        if let Some((raw_userinfo, _host)) = authority.rsplit_once('@') {
            if raw_userinfo.is_empty() {
                return;
            }
            if let Some((_, raw_password)) = raw_userinfo.split_once(':') {
                needles.push(Zeroizing::new(raw_userinfo.as_bytes().to_vec()));
                let decoded_userinfo = percent_decode_bytes(raw_userinfo);
                if !decoded_userinfo.is_empty() {
                    needles.push(Zeroizing::new(decoded_userinfo));
                }
                if !raw_password.is_empty() {
                    needles.push(Zeroizing::new(raw_password.as_bytes().to_vec()));
                    let decoded_password = percent_decode_bytes(raw_password);
                    if !decoded_password.is_empty() {
                        needles.push(Zeroizing::new(decoded_password));
                    }
                }
            } else {
                // Username-only proxy credentials (no password): require trailing `@` to avoid redacting common words.
                needles.push(Zeroizing::new(format!("{raw_userinfo}@").into_bytes()));
                let mut decoded_with_at = percent_decode_bytes(raw_userinfo);
                if !decoded_with_at.is_empty() {
                    decoded_with_at.push(b'@');
                    needles.push(Zeroizing::new(decoded_with_at));
                }
            }
        }
    }
}

fn percent_decode_bytes(raw: &str) -> Vec<u8> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn is_valid_secret_ref(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !value.contains("..")
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use async_trait::async_trait;
    use zen_agent_ports::SecretResolutionPort;

    use super::*;
    use crate::{InMemoryProtectedSecretBackend, ProtectedSecretBackend};

    #[derive(Clone)]
    struct FailingBackend;

    #[async_trait]
    impl ProtectedSecretBackend for FailingBackend {
        async fn set_secret(&self, _account: &str, _secret: &str) -> Result<()> {
            anyhow::bail!("keyring locked")
        }
        async fn get_secret(&self, _account: &str) -> Result<Option<String>> {
            anyhow::bail!("keyring locked")
        }
        async fn delete_secret(&self, _account: &str) -> Result<()> {
            anyhow::bail!("keyring locked")
        }
    }

    #[tokio::test]
    async fn secret_resolver_maps_missing_and_invalid_refs_to_program_secret_unavailable() {
        let backend = InMemoryProtectedSecretBackend::default();
        let resolver = ProtectedProgramSecretResolver::new(backend.clone());

        let missing_err = resolver.resolve_secret("animation.token").await.unwrap_err();
        assert!(
            missing_err.to_string().contains("program.secret_unavailable"),
            "unexpected error: {missing_err}"
        );

        let bad_ref_err = resolver.resolve_secret("../bad/ref").await.unwrap_err();
        assert!(bad_ref_err.to_string().contains("program.secret_unavailable"));

        resolver
            .store_secret("animation.token", "tok_live_secret_98765")
            .await
            .unwrap();
        let resolved = resolver.resolve_secret("animation.token").await.unwrap();
        assert_eq!(resolved.as_str(), "tok_live_secret_98765");
        let debug_str = format!("{resolver:?}");
        assert!(!debug_str.contains("tok_live_secret_98765"));

        backend
            .set_secret(&program_secret_account_key("empty.token"), "   ")
            .await
            .unwrap();
        let empty_err = resolver.resolve_secret("empty.token").await.unwrap_err();
        assert!(empty_err.to_string().contains("program.secret_unavailable"));

        let failing_resolver = ProtectedProgramSecretResolver::new(FailingBackend);
        let backend_err = failing_resolver
            .resolve_secret("animation.token")
            .await
            .unwrap_err();
        assert!(backend_err.to_string().contains("program.secret_unavailable"));
        assert!(!backend_err.to_string().contains("tok_live_secret_98765"));
    }

    #[test]
    fn redact_sensitive_bytes_scrubs_credential_named_allowlist_values() {
        let env_values = BTreeMap::from([
            (
                "HTTP_AUTHORIZATION".to_owned(),
                "Bearer sk-live-abcdef123456".to_owned(),
            ),
            ("SSH_AUTH_SOCK".to_owned(), "/tmp/agent.1234".to_owned()),
        ]);
        let input = b"hdr=Bearer sk-live-abcdef123456 sock=/tmp/agent.1234";
        let (out, count) = redact_sensitive_bytes(input, &[], &env_values);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("hdr=[REDACTED]"), "{text}");
        // A non-credential allowlist value is left untouched so ordinary output
        // (paths, feature flags) stays readable.
        assert!(text.contains("sock=/tmp/agent.1234"), "{text}");
        assert_eq!(count, 1);
    }

    #[test]
    fn redact_sensitive_bytes_scrubs_secrets_longest_first_and_proxy_userinfo() {
        let env_values = BTreeMap::from([(
            "HTTPS_PROXY".to_owned(),
            "http://alice:s3cr3t%2Bpass@proxy.local:8080".to_owned(),
        )]);
        let input = b"tok=abc123456 prefix=abc proxy=http://alice:s3cr3t%2Bpass@proxy.local:8080 pass=s3cr3t+pass frag=RE";
        let (out, count) = redact_sensitive_bytes(
            input,
            &["abc", "abc123456", "s3cr3t+pass", "RE"],
            &env_values,
        );
        let text = String::from_utf8(out).unwrap();
        assert_eq!(
            text,
            "tok=[REDACTED] prefix=[REDACTED] proxy=http://[REDACTED]@proxy.local:8080 pass=[REDACTED] frag=[REDACTED]"
        );
        assert_eq!(count, 5);
    }

    #[test]
    fn redact_sensitive_bytes_handles_non_utf8_and_percent_encoded_proxy_passwords() {
        let env_values = BTreeMap::from([
            (
                "HTTPS_PROXY".to_owned(),
                "http://user:raw%20pw@proxy.internal:3128".to_owned(),
            ),
            (
                "HTTP_PROXY".to_owned(),
                "http://tokonly@proxy.internal:3128".to_owned(),
            ),
            (
                "REPO_URL".to_owned(),
                "https://git@github.com/org/repo.git".to_owned(),
            ),
        ]);
        let mut payload = vec![0xff, 0xfe];
        payload.extend_from_slice(
            b" enc=raw%20pw dec=raw pw tokurl=http://tokonly@proxy.internal repo_user=git ",
        );
        payload.push(0x80);
        let (out, count) = redact_sensitive_bytes(&payload, &[], &env_values);
        assert_eq!(count, 3);
        assert!(out.starts_with(&[0xff, 0xfe]));
        assert!(out.ends_with(&[0x80]));
        let text = String::from_utf8_lossy(&out);
        assert!(
            text.contains("enc=[REDACTED] dec=[REDACTED] tokurl=http://[REDACTED]proxy.internal repo_user=git "),
            "unexpected redacted text: {text}"
        );
    }

    #[tokio::test]
    async fn store_secret_rejects_control_characters() {
        let resolver = ProtectedProgramSecretResolver::new(InMemoryProtectedSecretBackend::default());
        assert!(resolver.store_secret("animation.token", "abc\0def").await.is_err());
        assert!(resolver.store_secret("animation.token", "abc\ndef").await.is_err());
    }
}

#[cfg(test)]
mod presigned_url_tests {
    use super::*;

    #[test]
    fn redact_sensitive_bytes_redacts_presigned_urls_without_secret_needles() {
        let input = b"url=https://bucket.oss-cn-beijing.aliyuncs.com/shot3.mp4?OSSAccessKeyId=LTAI5tXXXX&Expires=1799999999&Signature=abc%2Fdef%3D&x-oss-process=video";
        let env = BTreeMap::new();
        let (out, count) = redact_sensitive_bytes(input, &[], &env);
        let text = String::from_utf8(out.clone()).expect("utf8");
        assert_eq!(count, 3);
        assert_eq!(
            text,
            "url=https://bucket.oss-cn-beijing.aliyuncs.com/shot3.mp4?OSSAccessKeyId=[REDACTED]&Expires=[REDACTED]&Signature=[REDACTED]&x-oss-process=video"
        );
        let (again, second_count) = redact_sensitive_bytes(&out, &[], &env);
        assert_eq!(again, out);
        assert_eq!(second_count, 0);
    }

    #[test]
    fn redact_sensitive_bytes_merges_literal_secret_and_presigned_url_counts() {
        let input = b"token LITERAL_SECRET_VALUE https://alice:hunter2@media.internal/clip.mp4";
        let env = BTreeMap::new();
        let (out, count) = redact_sensitive_bytes(input, &["LITERAL_SECRET_VALUE"], &env);
        let text = String::from_utf8(out).expect("utf8");
        assert_eq!(count, 2);
        assert_eq!(text, "token [REDACTED] https://[REDACTED]@media.internal/clip.mp4");
    }

    #[test]
    fn redact_sensitive_bytes_handles_non_utf8_streams_and_json_escaped_urls() {
        let env = BTreeMap::new();
        let raw = b"\xff https://bucket.oss-cn-beijing.aliyuncs.com/shot3.mp4?Signature=abc \xfe";
        let (out, count) = redact_sensitive_bytes(raw, &[], &env);
        let lossy = String::from_utf8_lossy(&out);
        assert_eq!(count, 1);
        assert!(!lossy.contains("Signature=abc"), "{lossy}");
        assert!(lossy.contains("Signature=[REDACTED]"));
        assert_eq!(out.first().copied(), Some(0xff));

        let json_input = br#"{"download":"https:\/\/bucket.oss-cn-beijing.aliyuncs.com\/shot3.mp4?OSSAccessKeyId=LTAI5tXXXX\u0026Signature=abc%2Fdef%3D\u0026x-oss-process=video"}"#;
        let (out, count) = redact_sensitive_bytes(json_input, &[], &env);
        let value: serde_json::Value = serde_json::from_slice(&out).expect("json");
        let url = value["download"].as_str().expect("download url");
        assert!(count >= 2);
        assert!(url.contains("OSSAccessKeyId=[REDACTED]"), "{url}");
        assert!(url.contains("Signature=[REDACTED]"), "{url}");
        assert!(url.contains("x-oss-process=video"), "{url}");
        assert!(!String::from_utf8_lossy(&out).contains("LTAI5tXXXX"));
        let (again, second_count) = redact_sensitive_bytes(&out, &[], &env);
        assert_eq!(again, out);
        assert_eq!(second_count, 0);

        let nested_json = br#"{"output_json":"{\"download\":\"https:\\/\\/bucket.oss-cn-beijing.aliyuncs.com\\/shot3.mp4?OSSAccessKeyId=LTAI5tXXXX\\u0026Signature=abc%2Fdef%3D\"}"}"#;
        let (out, count) = redact_sensitive_bytes(nested_json, &[], &env);
        let outer: serde_json::Value = serde_json::from_slice(&out).expect("outer json");
        let inner: serde_json::Value =
            serde_json::from_str(outer["output_json"].as_str().expect("inner string"))
                .expect("inner json");
        let url = inner["download"].as_str().expect("download");
        assert!(count >= 2);
        assert!(url.contains("OSSAccessKeyId=[REDACTED]"), "{url}");
        assert!(url.contains("Signature=[REDACTED]"), "{url}");
        assert!(!String::from_utf8_lossy(&out).contains("LTAI5tXXXX"));
    }
}
