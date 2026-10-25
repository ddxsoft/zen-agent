use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde_json::{json, Value};
use std::{
    fs,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use tokio_rustls::{
    rustls::{
        pki_types::{CertificateDer, PrivatePkcs8KeyDer},
        ServerConfig,
    },
    TlsAcceptor,
};
use zen_agent_adapters::mobile_access::oidc::{extract_bearer, OidcConfig, OidcVerifier};
use zen_agent_domain::mobile_access::OwnerKey;
use zen_agent_ports::mobile_access::{IdentityVerifierPort, OwnerStatusPort};

struct Fixture {
    dir: TempDir,
    url: String,
    count: Arc<AtomicUsize>,
    mode: Arc<AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("ca.der"),
        include_bytes!("fixtures/mobile/ca.der"),
    )
    .unwrap();
    fs::write(dir.path().join("member.json"),r#"{"issuer":"https://issuer.fixture","subject":"member-a","instance_id":"a","enabled":true}"#).unwrap();
    let tls = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(
                include_bytes!("fixtures/mobile/tls-cert.der").to_vec(),
            )],
            PrivatePkcs8KeyDer::from(include_bytes!("fixtures/mobile/tls-key.der").to_vec()).into(),
        )
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(tls));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "https://localhost:{}/jwks",
        listener.local_addr().unwrap().port()
    );
    let count = Arc::new(AtomicUsize::new(0));
    let mode = Arc::new(AtomicUsize::new(0));
    let c = count.clone();
    let m = mode.clone();
    let task = tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let a = acceptor.clone();
            let c = c.clone();
            let m = m.clone();
            tokio::spawn(async move {
                let Ok(mut stream) = a.accept(tcp).await else {
                    return;
                };
                let mut input = vec![0; 8192];
                let _ = stream.read(&mut input).await;
                c.fetch_add(1, Ordering::SeqCst);
                let mode = m.load(Ordering::SeqCst);
                if mode == 3 {
                    tokio::time::sleep(std::time::Duration::from_secs(6)).await;
                }
                let body = if mode == 1 {
                    "x".repeat(65537)
                } else {
                    json!({"keys":[serde_json::from_str::<Value>(include_str!("fixtures/mobile/public-jwk.json")).unwrap()]}).to_string()
                };
                let head = if mode == 2 {
                    "HTTP/1.1 302 Found\r\nLocation: https://attacker.invalid/jwks\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
                } else {
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len())
                };
                let _ = stream.write_all(head.as_bytes()).await;
                if mode != 2 {
                    let _ = stream.write_all(body.as_bytes()).await;
                }
                let _ = stream.shutdown().await;
            });
        }
    });
    Fixture {
        dir,
        url,
        count,
        mode,
        task,
    }
}
fn config(f: &Fixture) -> OidcConfig {
    OidcConfig {
        issuer: "https://issuer.fixture".into(),
        audience: "mobile".into(),
        jwks_url: f.url.clone(),
        subject: "member-a".into(),
        instance_id: "a".into(),
        member_file: f.dir.path().join("member.json"),
        ca_file: Some(f.dir.path().join("ca.der")),
    }
}
fn claims() -> Value {
    let n = time::OffsetDateTime::now_utc().unix_timestamp();
    json!({"iss":"https://issuer.fixture","aud":"mobile","sub":"member-a","iat":n,"nbf":n-1,"exp":n+3600})
}
fn token(claims: Value, typ: &str, kid: &str) -> String {
    let mut h = Header::new(Algorithm::RS256);
    h.typ = Some(typ.into());
    h.kid = Some(kid.into());
    encode(
        &h,
        &claims,
        &EncodingKey::from_rsa_der(include_bytes!("fixtures/mobile/rs256-private.der")),
    )
    .unwrap()
}

#[tokio::test]
async fn jwt_requires_signature_issuer_audience_and_access_type() {
    let f = fixture().await;
    let v = OidcVerifier::new(config(&f)).unwrap();
    let good = token(claims(), "at+jwt", "fixture");
    let p = v.verify_bearer(&good).await.unwrap();
    assert_eq!(p.owner.subject(), "member-a");
    for (key, value) in [
        ("iss", json!("https://other.fixture")),
        ("aud", json!("other")),
        ("sub", json!("")),
        ("exp", json!(1)),
        (
            "nbf",
            json!(time::OffsetDateTime::now_utc().unix_timestamp() + 1000),
        ),
        (
            "iat",
            json!(time::OffsetDateTime::now_utc().unix_timestamp() + 1000),
        ),
    ] {
        let mut c = claims();
        c[key] = value;
        assert!(
            v.verify_bearer(&token(c, "at+jwt", "fixture"))
                .await
                .is_err(),
            "accepted bad claim {key}"
        );
    }
    assert!(v
        .verify_bearer(&token(claims(), "JWT", "fixture"))
        .await
        .is_err());
    let mut bad = good.clone().into_bytes();
    let n = bad.len() - 8;
    bad[n] = if bad[n] == b'A' { b'B' } else { b'A' };
    assert!(v
        .verify_bearer(std::str::from_utf8(&bad).unwrap())
        .await
        .is_err());
    let mut h = Header::new(Algorithm::HS256);
    h.typ = Some("at+jwt".into());
    h.kid = Some("fixture".into());
    let hs = encode(
        &h,
        &claims(),
        &EncodingKey::from_secret(b"public-key-is-not-a-secret"),
    )
    .unwrap();
    assert!(v.verify_bearer(&hs).await.is_err());
    assert!(v.verify_bearer("eyJhbGciOiJub25lIn0.e30.").await.is_err());
    assert!(extract_bearer(&[]).is_err());
    assert!(extract_bearer(&["Bearer first", "Bearer second"]).is_err());
    assert!(extract_bearer(&["Basic test"]).is_err());
    assert_eq!(extract_bearer(&["Bearer good"]).unwrap(), "good");
    let error = v
        .verify_bearer("TEST_BEARER_SHOULD_NEVER_LEAK")
        .await
        .unwrap_err();
    assert!(!format!("{error:?}").contains("TEST_BEARER"));
}

#[tokio::test]
async fn keycloak_access_token_is_accepted_and_id_token_is_rejected() {
    let f = fixture().await;
    let mut keycloak_config = config(&f);
    keycloak_config.audience = "yunqi-mobile-api".into();
    let keycloak = OidcVerifier::new(keycloak_config).unwrap();

    let mut access_claims = claims();
    access_claims["aud"] = json!("yunqi-mobile-api");
    access_claims["typ"] = json!("Bearer");
    let access = token(access_claims.clone(), "JWT", "fixture");
    assert!(keycloak.verify_bearer(&access).await.is_ok());

    let mut id_claims = access_claims.clone();
    id_claims["typ"] = json!("ID");
    assert!(keycloak
        .verify_bearer(&token(id_claims, "JWT", "fixture"))
        .await
        .is_err());

    let mut unmarked_claims = access_claims.clone();
    unmarked_claims.as_object_mut().unwrap().remove("typ");
    assert!(keycloak
        .verify_bearer(&token(unmarked_claims, "JWT", "fixture"))
        .await
        .is_err());

    let mut wrong_audience_claims = access_claims;
    wrong_audience_claims["aud"] = json!("yunqi-mobile");
    assert!(keycloak
        .verify_bearer(&token(wrong_audience_claims, "JWT", "fixture"))
        .await
        .is_err());

    let legacy = OidcVerifier::new(config(&f)).unwrap();
    assert!(legacy
        .verify_bearer(&token(claims(), "at+jwt", "fixture"))
        .await
        .is_ok());
}

#[tokio::test]
async fn identity_requires_enabled_instance_owner() {
    let f = fixture().await;
    let v = OidcVerifier::new(config(&f)).unwrap();
    let good = token(claims(), "at+jwt", "fixture");
    assert!(v.verify_bearer(&good).await.is_ok());
    let wrong = OwnerKey::new("https://issuer.fixture", "member-b", "a").unwrap();
    assert!(!v.is_enabled(&wrong).await.unwrap());
    let wrong = OwnerKey::new("https://issuer.fixture", "member-a", "b").unwrap();
    assert!(!v.is_enabled(&wrong).await.unwrap());
    fs::write(f.dir.path().join("member.json"),r#"{"issuer":"https://issuer.fixture","subject":"member-a","instance_id":"a","enabled":false}"#).unwrap();
    assert!(v.verify_bearer(&good).await.is_err());
    fs::write(f.dir.path().join("member.json"), "bad-json").unwrap();
    assert!(v.verify_bearer(&good).await.is_err());
}
#[tokio::test]
async fn jwks_refresh_is_bounded_and_pinned() {
    let f = fixture().await;
    let v = Arc::new(OidcVerifier::new(config(&f)).unwrap());
    let good = token(claims(), "at+jwt", "fixture");
    let (a, b) = tokio::join!(v.verify_bearer(&good), v.verify_bearer(&good));
    assert!(a.is_ok() && b.is_ok());
    assert_eq!(f.count.load(Ordering::SeqCst), 1);
    let bad = token(claims(), "at+jwt", "unknown");
    let _ = v.verify_bearer(&bad).await;
    for _ in 0..5 {
        assert!(v.verify_bearer(&bad).await.is_err());
    }
    assert!(f.count.load(Ordering::SeqCst) <= 2);
    for mode in [1, 2, 3] {
        f.mode.store(mode, Ordering::SeqCst);
        let other = OidcVerifier::new(config(&f)).unwrap();
        assert_eq!(other.verify_bearer(&good).await.unwrap_err().status, 503);
    }
    let mut c = config(&f);
    c.jwks_url = "http://localhost/jwks".into();
    assert!(OidcVerifier::new(c).is_err());
    let mut c = config(&f);
    c.ca_file = None;
    let untrusted = OidcVerifier::new(c).unwrap();
    assert!(untrusted.verify_bearer(&good).await.is_err());
}

#[derive(Clone)]
struct LogBuffer(Arc<std::sync::Mutex<Vec<u8>>>);
impl std::io::Write for LogBuffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogBuffer {
    type Writer = Self;
    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}
#[tokio::test]
async fn authentication_failure_logs_neither_bearer_nor_sensitive_claims() {
    use tracing::instrument::WithSubscriber;
    let f = fixture().await;
    let verifier = OidcVerifier::new(config(&f)).unwrap();
    let buffer = LogBuffer(Arc::new(std::sync::Mutex::new(Vec::new())));
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(buffer.clone())
        .finish();
    let marker = "PRIVATE_RESEARCH_CLAIM_MUST_NOT_BE_LOGGED";
    let mut bad = claims();
    bad["iss"] = json!(marker);
    let bearer = token(bad, "at+jwt", "fixture");
    let result = verifier
        .verify_bearer(&bearer)
        .with_subscriber(subscriber)
        .await;
    assert!(result.is_err());
    let logs = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    assert!(!logs.contains(&bearer));
    assert!(!logs.contains(marker));
}
