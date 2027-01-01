//! v0.31.3 end-to-end acceptance suite over a real loopback TCP listener.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use zen_agent_app::{RuntimeTestBuilder, ZenAgentApp};
use zen_agent_http::workbench::providers::{
    redact_provider_base_url, WorkbenchProviderControlError, WorkbenchProviderControlPort,
    WorkbenchProviderModel, WorkbenchProviderModelSwitch, WorkbenchProviderModels,
    WorkbenchProviderProfileDeleteOutcome, WorkbenchProviderProfileSummary,
    WorkbenchProviderProfileSwitch, WorkbenchProviderProfileTestOutcome,
    WorkbenchProviderProfileUpsertOutcome, WorkbenchProviderProfileUpsertRequest,
    WorkbenchProviderProfiles, WorkbenchProviderStatus,
};
use zen_agent_http::workbench::{router, WorkbenchConfig, WorkbenchState};

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const ALLOWED_ORIGIN: &str = "http://127.0.0.1:5173";

#[derive(Default)]
struct MockProviderState {
    active_model: String,
    active_profile_name: Option<String>,
    base_url: Option<String>,
    models: Vec<WorkbenchProviderModel>,
    profiles: Vec<WorkbenchProviderProfileSummary>,
}

struct MockProviderControl {
    state: Mutex<MockProviderState>,
}

impl MockProviderControl {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(MockProviderState {
                active_model: "model-a".to_owned(),
                active_profile_name: Some("default".to_owned()),
                base_url: Some(
                    "https://user:secret@api.example/v1?api_key=sk-e2e-secret#frag".to_owned(),
                ),
                models: vec![
                    WorkbenchProviderModel {
                        model: "model-a".to_owned(),
                        display_name: "Model A".to_owned(),
                        max_context_units: Some(8000),
                        supports_tools: true,
                        supports_streaming: true,
                    },
                    WorkbenchProviderModel {
                        model: "model-b".to_owned(),
                        display_name: "Model B".to_owned(),
                        max_context_units: Some(4000),
                        supports_tools: true,
                        supports_streaming: false,
                    },
                ],
                profiles: vec![
                    WorkbenchProviderProfileSummary {
                        profile_name: "default".to_owned(),
                        provider: "openai-compatible".to_owned(),
                        active_model: "model-a".to_owned(),
                        base_url_redacted: Some("https://api.example/v1".to_owned()),
                        model_count: 2,
                        latest_check_status: Some("passed".to_owned()),
                        revision: 1,
                        api_format: "openai_compatible".to_owned(),
                        default_model: "model-a".to_owned(),
                        api_key_env: None,
                        has_secret: false,
                        secret_hint: None,
                        api_version: None,
                        models: Vec::new(),
                    },
                    WorkbenchProviderProfileSummary {
                        profile_name: "backup".to_owned(),
                        provider: "stub".to_owned(),
                        active_model: "backup-model".to_owned(),
                        base_url_redacted: None,
                        model_count: 1,
                        latest_check_status: None,
                        revision: 1,
                        api_format: "stub".to_owned(),
                        default_model: "backup-model".to_owned(),
                        api_key_env: None,
                        has_secret: false,
                        secret_hint: None,
                        api_version: None,
                        models: Vec::new(),
                    },
                ],
            }),
        })
    }

    fn status(&self, guard: &MockProviderState) -> WorkbenchProviderStatus {
        WorkbenchProviderStatus {
            provider: "openai-compatible".to_owned(),
            active_model: guard.active_model.clone(),
            active_profile_name: guard.active_profile_name.clone(),
            base_url_redacted: redact_provider_base_url(guard.base_url.as_deref()),
            runtime_implementation: "openai_compatible".to_owned(),
            configured_model_count: guard.models.len(),
            latest_check_status: Some("passed".to_owned()),
        }
    }
}

#[axum::async_trait]
impl WorkbenchProviderControlPort for MockProviderControl {
    async fn get_provider_status(
        &self,
    ) -> Result<WorkbenchProviderStatus, WorkbenchProviderControlError> {
        let guard = self.state.lock().unwrap();
        Ok(self.status(&guard))
    }

    async fn list_models(&self) -> Result<WorkbenchProviderModels, WorkbenchProviderControlError> {
        let guard = self.state.lock().unwrap();
        Ok(WorkbenchProviderModels {
            active_model: guard.active_model.clone(),
            models: guard.models.clone(),
        })
    }

    async fn switch_model(
        &self,
        model: &str,
    ) -> Result<WorkbenchProviderModelSwitch, WorkbenchProviderControlError> {
        let mut guard = self.state.lock().unwrap();
        if !guard.models.iter().any(|entry| entry.model == model) {
            return Err(WorkbenchProviderControlError::InvalidInput);
        }
        let previous_model = std::mem::replace(&mut guard.active_model, model.to_owned());
        let status = self.status(&guard);
        Ok(WorkbenchProviderModelSwitch {
            previous_model,
            status,
        })
    }

    async fn list_provider_profiles(
        &self,
    ) -> Result<WorkbenchProviderProfiles, WorkbenchProviderControlError> {
        let guard = self.state.lock().unwrap();
        Ok(WorkbenchProviderProfiles {
            active_profile_name: guard.active_profile_name.clone(),
            profiles: guard.profiles.clone(),
        })
    }

    async fn switch_provider_profile(
        &self,
        profile_name: &str,
    ) -> Result<WorkbenchProviderProfileSwitch, WorkbenchProviderControlError> {
        let mut guard = self.state.lock().unwrap();
        let Some(profile) = guard
            .profiles
            .iter()
            .find(|profile| profile.profile_name == profile_name)
            .cloned()
        else {
            return Err(WorkbenchProviderControlError::NotFound);
        };
        let previous_profile_name = std::mem::replace(
            &mut guard.active_profile_name,
            Some(profile_name.to_owned()),
        );
        guard.active_model = profile.active_model;
        let status = self.status(&guard);
        Ok(WorkbenchProviderProfileSwitch {
            previous_profile_name,
            status,
        })
    }

    async fn upsert_provider_profile(
        &self,
        _profile_name: &str,
        _request: WorkbenchProviderProfileUpsertRequest,
    ) -> Result<WorkbenchProviderProfileUpsertOutcome, WorkbenchProviderControlError> {
        Err(WorkbenchProviderControlError::Unavailable)
    }

    async fn delete_provider_profile(
        &self,
        _profile_name: &str,
        _expected_revision: u64,
    ) -> Result<WorkbenchProviderProfileDeleteOutcome, WorkbenchProviderControlError> {
        Err(WorkbenchProviderControlError::Unavailable)
    }

    async fn test_provider_profile(
        &self,
        _profile_name: &str,
    ) -> Result<WorkbenchProviderProfileTestOutcome, WorkbenchProviderControlError> {
        Err(WorkbenchProviderControlError::Unavailable)
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    app: ZenAgentApp,
    db_path: std::path::PathBuf,
    client: Client,
    addr: SocketAddr,
    state: WorkbenchState,
    server: tokio::task::JoinHandle<std::io::Result<()>>,
}

impl Fixture {
    async fn new() -> Result<Self> {
        Self::build(None, true).await
    }

    async fn build(model: Option<ContextModel>, enabled: bool) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(&workspace)?;
        let db_path = dir.path().join("db/runtime.sqlite3");
        std::fs::create_dir_all(db_path.parent().expect("db parent"))?;
        let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
        let builder = RuntimeTestBuilder::sqlite()
            .with_database_url(db_url)
            .with_workspace_root(workspace.clone());
        let app = match model {
            Some(model) => builder.build_app_with_chat_model(model).await?,
            None => builder.build_app().await?,
        };
        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
        let addr = listener.local_addr()?;
        let state = WorkbenchState::new(
            app.clone(),
            WorkbenchConfig {
                listen_address: addr,
                allowed_origins: vec![
                    ALLOWED_ORIGIN.to_owned(),
                    "http://localhost:5173".to_owned(),
                    "tauri://localhost".to_owned(),
                ],
                static_dir: None,
                max_sse_connections: 8,
            },
            TOKEN,
        )
        .with_provider_control(MockProviderControl::new())
        .with_session_context_read(enabled);
        let app_router = router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
        let shutdown = state.shutdown_token();
        let server = tokio::spawn(async move {
            axum::serve(listener, app_router)
                .with_graceful_shutdown(async move {
                    shutdown.cancelled().await;
                })
                .await
        });
        let client = Client::builder().no_proxy().build()?;
        Ok(Self {
            _dir: dir,
            app,
            db_path,
            client,
            addr,
            state,
            server,
        })
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<(StatusCode, Value)> {
        let mut builder = self
            .client
            .request(method, self.url(path))
            .bearer_auth(TOKEN)
            .header("origin", ALLOWED_ORIGIN);
        if !query.is_empty() {
            builder = builder.query(query);
        }
        if let Some(body) = body {
            builder = builder.json(body);
        }
        let response = tokio::time::timeout(Duration::from_secs(20), builder.send())
            .await
            .context("http request timeout")??;
        let status = response.status();
        let bytes = tokio::time::timeout(Duration::from_secs(20), response.bytes())
            .await
            .context("http response body timeout")??;
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
        };
        Ok((status, body))
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<(StatusCode, Value)> {
        self.request(Method::GET, path, query, None).await
    }

    async fn create_session(&self) -> Result<String> {
        let (status, body) = self
            .request(
                Method::POST,
                "/api/workbench/v1/sessions",
                &[],
                Some(&json!({"title": "v0313 e2e"})),
            )
            .await?;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body["session_id"]
            .as_str()
            .context("session_id")
            .map(str::to_owned)
    }

    async fn stop(self) -> Result<()> {
        self.state.shutdown_and_drain().await;
        if tokio::time::timeout(Duration::from_secs(5), self.server)
            .await
            .is_err()
        {
            // timeout is acceptable; server is dropped
        }
        Ok(())
    }
}

#[tokio::test]
async fn e2e_workbench_provider_models_and_profile_hot_switch() -> Result<()> {
    let fixture = Fixture::new().await?;

    let (status, capabilities) = fixture.get("/api/workbench/v1/capabilities", &[]).await?;
    assert_eq!(status, StatusCode::OK, "{capabilities}");
    for feature in [
        "fixed_program",
        "execpolicy",
        "output_artifacts",
        "skill_stages",
        "plan_mode",
        "sse_events",
        "provider_control",
        "workspace_files",
        "memories",
    ] {
        assert_eq!(capabilities["features"][feature], true, "{feature}");
    }

    let (status, body) = fixture
        .get("/api/workbench/v1/provider/status", &[])
        .await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema_version"], "zen.workbench/v1");
    assert_eq!(body["status"]["active_model"], "model-a");
    assert_eq!(body["status"]["active_profile_name"], "default");
    assert_eq!(
        body["status"]["base_url_redacted"],
        "https://api.example/v1"
    );
    assert_eq!(body["status"]["latest_check_status"], "passed");
    let rendered = body.to_string();
    for forbidden in [
        "user",
        "secret",
        "sk-e2e-secret",
        "api_key",
        "secret_ref",
        "bootstrap_token",
    ] {
        assert!(!rendered.contains(forbidden), "{forbidden}: {rendered}");
    }

    let (status, body) = fixture
        .get("/api/workbench/v1/provider/models", &[])
        .await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active_model"], "model-a");
    assert_eq!(body["models"].as_array().expect("models").len(), 2);
    assert_eq!(body["models"][1]["supports_streaming"], false);

    let (status, body) = fixture
        .request(
            Method::PUT,
            "/api/workbench/v1/provider/model",
            &[],
            Some(&json!({"model": "model-b"})),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["previous_model"], "model-a");
    assert_eq!(body["status"]["active_model"], "model-b");

    let (status, body) = fixture
        .request(
            Method::PUT,
            "/api/workbench/v1/provider/model",
            &[],
            Some(&json!({"model": "missing-model"})),
        )
        .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "workbench.invalid_input");

    let (status, body) = fixture
        .request(
            Method::PUT,
            "/api/workbench/v1/provider/model",
            &[],
            Some(&json!({"model": "model-b", "unknown": true})),
        )
        .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "workbench.invalid_input");

    let (status, body) = fixture
        .get("/api/workbench/v1/provider/profiles", &[])
        .await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active_profile_name"], "default");
    assert_eq!(body["profiles"].as_array().expect("profiles").len(), 2);

    let (status, body) = fixture
        .request(
            Method::PUT,
            "/api/workbench/v1/provider/profile",
            &[],
            Some(&json!({"profile_name": "backup"})),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["previous_profile_name"], "default");
    assert_eq!(body["status"]["active_profile_name"], "backup");
    assert_eq!(body["status"]["active_model"], "backup-model");

    let (status, body) = fixture
        .request(
            Method::PUT,
            "/api/workbench/v1/provider/profile",
            &[],
            Some(&json!({"profile_name": "missing"})),
        )
        .await?;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"], "workbench.not_found");

    fixture.stop().await?;
    Ok(())
}

#[tokio::test]
async fn e2e_workbench_readonly_files_security_slicing_and_search() -> Result<()> {
    let fixture = Fixture::new().await?;
    let session_id = fixture.create_session().await?;
    let snapshot = fixture
        .app
        .session()
        .get_session(session_id.clone())
        .await?
        .context("session snapshot")?;
    let root = snapshot.authorization_root;
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::create_dir_all(root.join("docs"))?;
    std::fs::create_dir_all(root.join(".ssh"))?;
    std::fs::create_dir_all(root.join(".git"))?;
    std::fs::create_dir_all(root.join(".zen-agent/runtime"))?;
    std::fs::create_dir_all(root.join(".zen-agent/runtime-outputs"))?;
    std::fs::create_dir_all(root.join("target"))?;
    std::fs::write(
        root.join("src/main.rs"),
        "fn main() {}\nline foo(bar).* literal\n",
    )?;
    std::fs::write(
        root.join("docs/cn.txt"),
        "中文内容测试\nStraße mit Umlaut\n",
    )?;
    let mut blob = vec![0u8; 128];
    for (index, byte) in blob.iter_mut().enumerate().skip(100) {
        *byte = b'a' + (index as u8 % 26);
    }
    std::fs::write(root.join("blob.bin"), &blob)?;
    for (relative, content) in [
        (".env", "NEEDLE_SECRET_99"),
        (".ssh/id_rsa", "NEEDLE_SECRET_99"),
        (".git/HEAD", "ref: refs/heads/master"),
        ("target/x", "noise"),
        (".zen-agent/programs.toml", "programs = []"),
        (
            ".zen-agent/runtime/workbench.json",
            "{\"bootstrap_token\":\"NEEDLE_SECRET_99\"}",
        ),
        (".zen-agent/runtime-outputs/a.stdout", "NEEDLE_SECRET_99"),
    ] {
        std::fs::write(root.join(relative), content)?;
    }

    let files_path = format!("/api/workbench/v1/sessions/{session_id}/files");
    let content_path = format!("/api/workbench/v1/sessions/{session_id}/files/content");
    let search_path = format!("/api/workbench/v1/sessions/{session_id}/files/search");

    let (status, list) = fixture
        .get(
            &files_path,
            &[("path", "."), ("depth", "4"), ("limit", "500")],
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["schema_version"], "zen.workbench/v1");
    assert_eq!(list["root_path"], ".");
    let paths: Vec<&str> = list["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter_map(|entry| entry["path"].as_str())
        .collect();
    for expected in ["src", "src/main.rs", "docs", "docs/cn.txt", "blob.bin"] {
        assert!(paths.contains(&expected), "missing {expected}: {paths:?}");
    }
    for excluded in [
        ".env",
        ".ssh",
        ".ssh/id_rsa",
        ".git",
        "target",
        ".zen-agent/programs.toml",
        ".zen-agent/runtime",
        ".zen-agent/runtime-outputs",
    ] {
        assert!(
            !paths
                .iter()
                .any(|path| *path == excluded || path.starts_with(&format!("{excluded}/"))),
            "{excluded} leaked: {paths:?}"
        );
    }
    let rendered_list = list.to_string();
    assert!(
        !rendered_list.contains(&root.to_string_lossy().replace('\\', "\\\\")),
        "host root leaked: {rendered_list}"
    );
    assert!(!rendered_list.contains(&root.to_string_lossy().to_string()));
    for path in &paths {
        assert!(!path.starts_with('/') && !path.contains('\\') && !path.contains(':'));
    }
    let (_, limited_once) = fixture
        .get(
            &files_path,
            &[("path", "."), ("depth", "4"), ("limit", "2")],
        )
        .await?;
    let (_, limited_twice) = fixture
        .get(
            &files_path,
            &[("path", "."), ("depth", "4"), ("limit", "2")],
        )
        .await?;
    assert_eq!(limited_once["truncated"], true);
    assert_eq!(limited_once["entries"], limited_twice["entries"]);

    let (status, slice) = fixture
        .get(&content_path, &[("path", "docs/cn.txt")])
        .await?;
    assert_eq!(status, StatusCode::OK, "{slice}");
    assert_eq!(slice["content_trust"], "untrusted_workspace_content");
    assert_eq!(slice["content"], "中文内容测试\nStraße mit Umlaut\n");
    let (status, sliced) = fixture
        .get(
            &content_path,
            &[
                ("path", "docs/cn.txt"),
                ("offset_bytes", "1"),
                ("limit_bytes", "2"),
            ],
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{sliced}");
    assert_eq!(sliced["content"], "文");
    assert!(sliced["next_offset_bytes"].as_u64().unwrap() > 1);

    let mut collected = String::new();
    let mut offset = 0u64;
    loop {
        let offset_text = offset.to_string();
        let (status, slice) = fixture
            .get(
                &content_path,
                &[
                    ("path", "docs/cn.txt"),
                    ("offset_bytes", offset_text.as_str()),
                    ("limit_bytes", "1"),
                ],
            )
            .await?;
        assert_eq!(status, StatusCode::OK, "{slice}");
        if offset > 0 {
            assert!(slice["next_offset_bytes"].as_u64().unwrap() > offset || slice["eof"] == true);
        }
        collected.push_str(slice["content"].as_str().unwrap_or_default());
        offset = slice["next_offset_bytes"].as_u64().expect("next offset");
        if slice["eof"] == true {
            break;
        }
    }
    assert_eq!(collected, "中文内容测试\nStraße mit Umlaut\n");

    let (status, binary) = fixture
        .get(
            &content_path,
            &[
                ("path", "blob.bin"),
                ("offset_bytes", "100"),
                ("limit_bytes", "16"),
            ],
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{binary}");
    assert_eq!(binary["binary"], true);
    assert!(binary["content"].is_null());
    assert_eq!(binary["eof"], true);

    let (status, search) = fixture.get(&search_path, &[("q", "foo(bar).*")]).await?;
    assert_eq!(status, StatusCode::OK, "{search}");
    assert_eq!(search["schema_version"], "zen.workbench/v1");
    assert_eq!(search["content_trust"], "untrusted_workspace_content");
    let matches = search["matches"].as_array().expect("matches");
    assert_eq!(matches.len(), 1, "{matches:?}");
    assert_eq!(matches[0]["path"], "src/main.rs");
    assert_eq!(matches[0]["line_number"], 2);

    let (status, unicode) = fixture.get(&search_path, &[("q", "straße")]).await?;
    assert_eq!(status, StatusCode::OK, "{unicode}");
    let unicode_matches = unicode["matches"].as_array().expect("matches");
    assert_eq!(unicode_matches.len(), 1, "{unicode_matches:?}");
    assert_eq!(unicode_matches[0]["path"], "docs/cn.txt");
    assert!(unicode_matches[0]["line_preview"].as_str().unwrap().len() <= 256);

    let (status, hidden) = fixture
        .get(&search_path, &[("q", "NEEDLE_SECRET_99")])
        .await?;
    assert_eq!(status, StatusCode::OK, "{hidden}");
    assert_eq!(hidden["matches"].as_array().expect("matches").len(), 0);
    let (status, hidden_subdir) = fixture
        .get(
            &search_path,
            &[("q", "NEEDLE_SECRET_99"), ("path", ".zen-agent")],
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{hidden_subdir}");
    assert_eq!(
        hidden_subdir["matches"].as_array().expect("matches").len(),
        0
    );

    for sensitive in [
        ".env",
        ".ssh/id_rsa",
        ".zen-agent/programs.toml",
        ".zen-agent/runtime/workbench.json",
    ] {
        let (status, body) = fixture.get(&content_path, &[("path", sensitive)]).await?;
        assert_eq!(status, StatusCode::FORBIDDEN, "{sensitive}: {body}");
        assert_eq!(body["error"], "workbench.sensitive_path_denied");
    }
    for bad in ["..", "src/../../etc", "file.txt::$DATA", "CON"] {
        let (status, body) = fixture.get(&content_path, &[("path", bad)]).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
        assert_eq!(body["error"], "workbench.invalid_input");
    }
    for (path, query) in [
        (files_path.as_str(), vec![("limit", "1"), ("limit", "2")]),
        (files_path.as_str(), vec![("unknown", "1")]),
        (
            content_path.as_str(),
            vec![("path", "docs/cn.txt"), ("path", "src/main.rs")],
        ),
        (
            content_path.as_str(),
            vec![("path", "docs/cn.txt"), ("limit_bytes", "0")],
        ),
        (search_path.as_str(), vec![("q", "a"), ("q", "b")]),
        (search_path.as_str(), vec![("q", "a"), ("limit", "101")]),
        (search_path.as_str(), vec![("path", ".")]),
    ] {
        let (status, body) = fixture.get(path, &query).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path} {query:?}: {body}");
        assert_eq!(body["error"], "workbench.invalid_input");
    }
    let missing_session = "00000000-0000-0000-0000-000000000000";
    let (status, body) = fixture
        .get(
            &format!("/api/workbench/v1/sessions/{missing_session}/files"),
            &[],
        )
        .await?;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"], "workbench.not_found");

    fixture.stop().await?;
    Ok(())
}

#[tokio::test]
async fn e2e_workbench_memories_authority_scope_and_fk_safe_delete() -> Result<()> {
    let fixture = Fixture::new().await?;
    let session_id = fixture.create_session().await?;
    let memories_path = "/api/workbench/v1/memories";
    let recall_path = "/api/workbench/v1/memories/recall";

    let (status, demo) = fixture
        .request(
            Method::POST,
            memories_path,
            &[],
            Some(&json!({
                "scope": "WORKSPACE",
                "title": "Demo memory",
                "content": "alphaonly content",
                "authority_level": "verified_snapshot",
                "external_scope": "project:demo"
            })),
        )
        .await?;
    assert_eq!(status, StatusCode::CREATED, "{demo}");
    let demo_id = demo["item"]["memory_id"]
        .as_str()
        .context("demo memory id")?
        .to_owned();
    assert_eq!(demo["item"]["authority_level"], "verified_snapshot");
    assert!(!demo["item"]["created_at"]
        .as_str()
        .unwrap_or_default()
        .is_empty());
    assert!(!demo["item"]["updated_at"]
        .as_str()
        .unwrap_or_default()
        .is_empty());

    let (status, other) = fixture
        .request(
            Method::POST,
            memories_path,
            &[],
            Some(&json!({
                "scope": "WORKSPACE",
                "title": "Other memory",
                "content": "betaonly content",
                "authority_level": "advisory_preference",
                "external_scope": "project:other"
            })),
        )
        .await?;
    assert_eq!(status, StatusCode::CREATED, "{other}");

    let (status, session_memory) = fixture
        .request(
            Method::POST,
            memories_path,
            &[],
            Some(&json!({
                "scope": "SESSION",
                "session_id": session_id,
                "title": "Session memory",
                "content": "gamma only",
                "external_scope": "project:demo"
            })),
        )
        .await?;
    assert_eq!(status, StatusCode::CREATED, "{session_memory}");
    let session_memory_id = session_memory["item"]["memory_id"]
        .as_str()
        .context("session memory id")?
        .to_owned();

    let (status, list) = fixture
        .get(memories_path, &[("external_scope", "project:demo")])
        .await?;
    assert_eq!(status, StatusCode::OK, "{list}");
    let items = list["items"].as_array().expect("items");
    assert!(items
        .iter()
        .any(|item| item["memory_id"] == demo_id.as_str()));
    assert!(
        !items
            .iter()
            .any(|item| item["external_scope"] == "project:other"),
        "{items:?}"
    );

    let (status, body) = fixture.get(memories_path, &[("scope", "SESSION")]).await?;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "workbench.invalid_input");

    let (status, recall_demo) = fixture
        .request(
            Method::POST,
            recall_path,
            &[],
            Some(&json!({
                "query_text": "alphaonly",
                "scopes": ["WORKSPACE"],
                "external_scope": "project:demo"
            })),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{recall_demo}");
    let citations = recall_demo["citations"].as_array().expect("citations");
    assert!(
        citations
            .iter()
            .any(|citation| citation["memory_id"] == demo_id.as_str()),
        "{citations:?}"
    );

    let (status, recall_other) = fixture
        .request(
            Method::POST,
            recall_path,
            &[],
            Some(&json!({
                "query_text": "alphaonly",
                "scopes": ["WORKSPACE"],
                "external_scope": "project:other"
            })),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{recall_other}");
    assert!(
        recall_other["citations"]
            .as_array()
            .expect("citations")
            .is_empty(),
        "{recall_other}"
    );

    let workspace_id = demo["item"]["workspace_id"]
        .as_str()
        .unwrap_or("default")
        .to_owned();
    let pool = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        fixture.db_path.to_string_lossy().replace('\\', "/")
    ))
    .await?;
    sqlx::query("INSERT INTO memory_vector_index (memory_id, workspace_id, scope, index_revision, content_terms, updated_at) VALUES (?1, ?2, 'WORKSPACE', 1, 'alphaonly', '2026-12-22T00:00:00Z')")
        .bind(&demo_id)
        .bind(&workspace_id)
        .execute(&pool)
        .await?;
    sqlx::query("INSERT INTO memory_importance_records (workspace_id, memory_id, tag, signal, source, review_state, operator_note, created_at, updated_at) VALUES (?1, ?2, 'high', 'explicit_user_edict', 'operator_override', 'committed', NULL, '2026-12-22T00:00:00Z', '2026-12-22T00:00:00Z')")
        .bind(&workspace_id)
        .bind(&demo_id)
        .execute(&pool)
        .await?;
    let child_count = |pool: sqlx::SqlitePool, table: &'static str, id: String| async move {
        let query = format!("SELECT COUNT(*) FROM {table} WHERE memory_id = ?1");
        sqlx::query_scalar::<_, i64>(&query)
            .bind(id)
            .fetch_one(&pool)
            .await
    };
    assert_eq!(
        child_count(pool.clone(), "memory_vector_index", demo_id.clone()).await?,
        1
    );
    assert_eq!(
        child_count(pool.clone(), "memory_importance_records", demo_id.clone()).await?,
        1
    );
    assert_eq!(
        child_count(pool.clone(), "memory_fts_v2", demo_id.clone()).await?,
        1
    );

    let (status, deleted) = fixture
        .request(
            Method::DELETE,
            &format!("/api/workbench/v1/memories/{demo_id}"),
            &[],
            None,
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert_eq!(deleted["schema_version"], "zen.workbench/v1");
    assert_eq!(deleted["memory_id"], demo_id.as_str());
    assert_eq!(deleted["deleted"], true);

    for table in [
        "memories",
        "memory_vector_index",
        "memory_importance_records",
        "memory_fts_v2",
    ] {
        assert_eq!(
            child_count(pool.clone(), table, demo_id.clone()).await?,
            0,
            "{table} must be cleaned"
        );
    }
    let (status, after_list) = fixture
        .get(memories_path, &[("external_scope", "project:demo")])
        .await?;
    assert_eq!(status, StatusCode::OK, "{after_list}");
    assert!(
        !after_list["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|item| item["memory_id"] == demo_id.as_str()),
        "{after_list}"
    );
    let (status, recall_after) = fixture
        .request(
            Method::POST,
            recall_path,
            &[],
            Some(&json!({
                "query_text": "alphaonly",
                "scopes": ["WORKSPACE"],
                "external_scope": "project:demo"
            })),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{recall_after}");
    assert!(
        recall_after["citations"]
            .as_array()
            .expect("citations")
            .is_empty(),
        "{recall_after}"
    );

    let (status, body) = fixture
        .request(
            Method::DELETE,
            &format!("/api/workbench/v1/memories/{demo_id}"),
            &[],
            None,
        )
        .await?;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"], "workbench.not_found");

    let (status, deleted_session) = fixture
        .request(
            Method::DELETE,
            &format!("/api/workbench/v1/memories/{session_memory_id}"),
            &[],
            None,
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{deleted_session}");
    assert_eq!(deleted_session["deleted"], true);

    fixture.stop().await?;
    Ok(())
}

#[derive(Clone, Default)]
struct ContextModel(Arc<Mutex<Vec<zen_agent_domain::ChatCompletionRequest>>>);

#[async_trait::async_trait]
impl zen_agent_ports::ChatModelPort for ContextModel {
    async fn complete(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
    ) -> Result<zen_agent_domain::ChatCompletionResult> {
        self.0.lock().unwrap().push(request);
        Ok(zen_agent_domain::ChatCompletionResult {
            outcome: zen_agent_domain::ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: zen_agent_domain::ModelMessage::assistant("ok"),
            },
        })
    }

    async fn complete_attempt_with_usage(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
        _: &zen_agent_ports::ModelAttemptContext,
    ) -> Result<zen_agent_ports::ChatCompletionWithUsage> {
        Ok(zen_agent_ports::ChatCompletionWithUsage {
            completion: self.complete(request).await?,
            usage: Some(zen_agent_ports::NormalizedProviderUsage {
                input_tokens: Some(0),
                output_tokens: None,
                total_tokens: None,
            }),
        })
    }

    fn capability_metadata(&self) -> zen_agent_ports::ChatModelCapabilityMetadata {
        zen_agent_ports::ChatModelCapabilityMetadata {
            provider: "test".into(),
            model: "context".into(),
            streaming_state: "unsupported".into(),
            streaming_unsupported_reason: Some("test".into()),
            tool_calls_state: "supported".into(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8000),
        }
    }
}

async fn inspect_context(f: &Fixture, id: &str, status: StatusCode) -> Result<Value> {
    let response = f
        .client
        .get(f.url(&format!("/api/workbench/v1/sessions/{id}/context")))
        .header("origin", ALLOWED_ORIGIN)
        .bearer_auth(TOKEN)
        .send()
        .await?;
    assert_eq!(response.status(), status);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let text = response.text().await?;
    assert!(!text.contains("PRIVATE_SENTINEL"));
    let body: Value = serde_json::from_str(&text)?;
    if status == StatusCode::OK {
        assert_eq!(body.as_object().unwrap().len(), 8);
    } else {
        assert_eq!(body["error"], "workbench.not_found");
        assert!(!text.contains("units"));
    }
    Ok(body)
}

#[tokio::test]
async fn session_context_is_read_only() -> Result<()> {
    use sqlx::{Connection, SqliteConnection};
    use StatusCode as S;
    let model = ContextModel::default();
    let fixture = Fixture::build(Some(model.clone()), true).await?;
    let id = fixture.create_session().await?;
    let empty = inspect_context(&fixture, &id, S::OK).await?;
    assert_eq!(
        empty,
        json!({
            "state":"unavailable","estimated_input_units":null,"actual_input_tokens":null,
            "hard_input_limit_units":null,"source_units":null,"drop_reasons":[],
            "saved_units":null,"constraint_coverage":null
        })
    );
    let caps = "/api/workbench/v1/capabilities";
    assert_eq!(
        fixture.get(caps, &[]).await?.1["features"]["session_context_read"],
        true
    );
    inspect_context(&fixture, &uuid::Uuid::new_v4().to_string(), S::NOT_FOUND).await?;
    inspect_context(&fixture, "invalid", S::NOT_FOUND).await?;

    let mut db = SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new().filename(&fixture.db_path),
    )
    .await?;
    let control = fixture.create_session().await?;
    for session in [&control, &id] {
        fixture
            .app
            .session()
            .submit_prompt(session.clone(), "must keep PRIVATE_SENTINEL".into())
            .await?;
    }
    for (origin, auth, expected) in [
        (ALLOWED_ORIGIN, false, S::UNAUTHORIZED),
        ("https://untrusted.invalid", true, S::FORBIDDEN),
    ] {
        let mut req = fixture
            .client
            .get(fixture.url(&format!("/api/workbench/v1/sessions/{id}/context")))
            .header("origin", origin);
        if auth {
            req = req.bearer_auth(TOKEN);
        }
        let resp = req.send().await?;
        assert_eq!(resp.status(), expected);
        assert_eq!(resp.headers()["cache-control"], "no-store");
        assert!(!resp.text().await?.contains("units"));
    }
    // A dedicated observer detects any commits by another connection, even UPDATEs.
    let before: i64 = sqlx::query_scalar("PRAGMA data_version")
        .fetch_one(&mut db)
        .await?;
    for _ in 0..3 {
        let body = inspect_context(&fixture, &id, S::OK).await?;
        assert_eq!(body["state"], "available");
        assert_eq!(body["actual_input_tokens"], 0);
        assert!(body["estimated_input_units"].as_u64().unwrap() > 0);
        assert!(body["hard_input_limit_units"].is_u64());
        assert!(body["source_units"]["current_user"].is_u64());
        assert!(body["drop_reasons"].is_array());
        assert!(body["saved_units"].is_i64());
        assert_eq!(
            body["constraint_coverage"],
            json!({"required":1,"verified":1})
        );
    }
    let after: i64 = sqlx::query_scalar("PRAGMA data_version")
        .fetch_one(&mut db)
        .await?;
    assert_eq!(before, after);
    for session in [&control, &id] {
        fixture
            .app
            .session()
            .submit_prompt(session.clone(), "continue".into())
            .await?;
    }
    {
        let requests = model.0.lock().unwrap();
        assert_eq!(requests.len(), 4);
        assert!(
            requests[2] == requests[3],
            "inspection changed the next model request"
        );
    }

    for change in [
        "owner_id='other'",
        "workspace_id='other'",
        "project_id='other'",
        "session_kind='subagent'",
        "governance_stop_required=1",
    ] {
        sqlx::query(&format!("UPDATE sessions SET {change} WHERE session_id=?"))
            .bind(&control)
            .execute(&mut db)
            .await?;
        inspect_context(&fixture, &control, S::NOT_FOUND).await?;
        sqlx::query("UPDATE sessions SET (owner_id, workspace_id, project_id, session_kind, governance_stop_required) =
            (SELECT owner_id,workspace_id,project_id,session_kind,governance_stop_required FROM sessions WHERE session_id=?) WHERE session_id=?")
            .bind(&id).bind(&control).execute(&mut db).await?;
    }
    sqlx::query("UPDATE runtime_events SET payload_json=json_set(payload_json,
        '$.context_attempt_metrics_v1.before_units',
        (SELECT json_extract(payload_json,'$.estimated_input_units')-1 FROM runtime_events
        WHERE session_id=?1 AND event_kind='ContextFinalGuardEvaluated' ORDER BY sequence_no DESC LIMIT 1),
        '$.context_attempt_metrics_v1.saved_units',-1,
        '$.context_attempt_metrics_v1.drop_reasons.history_removed',2)
        WHERE session_id=?1 AND event_kind IN ('ModelCallStarted','ContextFinalGuardEvaluated')")
        .bind(&id).execute(&mut db).await?;
    let complete = inspect_context(&fixture, &id, S::OK).await?;
    assert_eq!(complete["state"], "available");
    assert_eq!(complete["saved_units"], -1);
    assert!(complete["drop_reasons"]
        .as_array()
        .unwrap()
        .contains(&json!({"reason":"history_removed","count":2})));

    // A duplicate before a long unrelated tail cannot be filtered out by task or sequence.
    sqlx::query(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<4096)
        INSERT INTO runtime_events
        SELECT 'older-'||i, ?1, -i, 'ProviderUsageRecorded',
               json_object('invocation_id','other-'||i), '2026-01-01T00:00:00Z' FROM n",
    )
    .bind(&id)
    .execute(&mut db)
    .await?;
    let duplicate: String = sqlx::query_scalar(
        "SELECT payload_json FROM runtime_events WHERE session_id=?
        AND event_kind='ProviderUsageRecorded' ORDER BY sequence_no DESC LIMIT 1",
    )
    .bind(&id)
    .fetch_one(&mut db)
    .await?;
    let replace_old_usage =
        "UPDATE runtime_events SET payload_json=? WHERE session_id=? AND sequence_no=-4096";
    sqlx::query(replace_old_usage)
        .bind(&duplicate)
        .bind(&id)
        .execute(&mut db)
        .await?;
    let doubled = inspect_context(&fixture, &id, S::OK).await?;
    assert!(doubled["actual_input_tokens"].is_null());
    assert_eq!(doubled["source_units"], complete["source_units"]);
    // SQLite selects the first duplicate object member, serde_json the last.
    // A conflicting invocation key must not hide a second matching usage.
    let conflict = duplicate.replacen('{', r#"{"invocation_id":"other","#, 1);
    sqlx::query(replace_old_usage)
        .bind(conflict)
        .bind(&id)
        .execute(&mut db)
        .await?;
    assert!(inspect_context(&fixture, &id, S::OK).await?["actual_input_tokens"].is_null());
    sqlx::query(replace_old_usage)
        .bind("{}")
        .bind(&id)
        .execute(&mut db)
        .await?;
    assert_eq!(inspect_context(&fixture, &id, S::OK).await?, complete);

    // Corrupt extensions cannot smuggle data through either key set.
    for field in ["source_units", "drop_reasons"] {
        let path = format!("$.context_attempt_metrics_v1.{field}.PRIVATE_SENTINEL");
        sqlx::query("UPDATE runtime_events SET payload_json=json_set(payload_json,?1,1)
            WHERE session_id=?2 AND event_kind IN ('ModelCallStarted','ContextFinalGuardEvaluated')")
            .bind(&path).bind(&id).execute(&mut db).await?;
        let invalid = inspect_context(&fixture, &id, S::OK).await?;
        assert!(invalid["source_units"].is_null() && invalid["actual_input_tokens"].is_null());
        assert_eq!(invalid["drop_reasons"], json!([]));
        sqlx::query("UPDATE runtime_events SET payload_json=json_remove(payload_json,?1)
            WHERE session_id=?2 AND event_kind IN ('ModelCallStarted','ContextFinalGuardEvaluated')")
            .bind(&path).bind(&id).execute(&mut db).await?;
    }
    assert_eq!(inspect_context(&fixture, &id, S::OK).await?, complete);
    // A matching key in another task still invalidates provider attribution.
    sqlx::query("UPDATE runtime_events SET payload_json=json_set(payload_json,'$.task_id','other','$.invocation_id',
        (SELECT json_extract(payload_json,'$.attempt_id') FROM runtime_events WHERE session_id=?1
        AND event_kind='ContextFinalGuardEvaluated' ORDER BY sequence_no DESC LIMIT 1))
        WHERE session_id=?1 AND event_kind='ProviderUsageRecorded' AND sequence_no =
        (SELECT min(sequence_no) FROM runtime_events WHERE session_id=?1 AND event_kind='ProviderUsageRecorded')")
        .bind(&id).execute(&mut db).await?;
    let ambiguous = inspect_context(&fixture, &id, S::OK).await?;
    assert_eq!(ambiguous["state"], "partial");
    assert!(ambiguous["actual_input_tokens"].is_null());

    for payload in ["{", &"x".repeat(131073)] {
        sqlx::query("UPDATE runtime_events SET payload_json=? WHERE session_id=? AND event_kind='ProviderUsageRecorded'
            AND sequence_no=(SELECT min(sequence_no) FROM runtime_events WHERE session_id=? AND event_kind='ProviderUsageRecorded')")
            .bind(payload).bind(&id).bind(&id).execute(&mut db).await?;
        assert!(inspect_context(&fixture, &id, S::OK).await?["actual_input_tokens"].is_null());
    }
    for (kind, payload, expected) in [
        (
            "ContextFinalGuardEvaluated",
            r#"{"hard_input_limit_units":5401,"estimated_input_units":5401,"private":"PRIVATE_SENTINEL"}"#,
            "partial",
        ),
        (
            "ContextFinalGuardEvaluated",
            r#"{"hard_input_limit_units":8,"estimated_input_units":10,"provider_call_allowed":false}"#,
            "partial",
        ),
        ("ModelCallStarted", "{}", "unavailable"),
        ("ContextFinalGuardEvaluated", "{", "unavailable"),
        (
            "ContextFinalGuardEvaluated",
            &"x".repeat(131073),
            "unavailable",
        ),
    ] {
        sqlx::query(
            "INSERT INTO runtime_events SELECT ?,session_id,max(sequence_no)+1,?,?,recorded_at
            FROM runtime_events WHERE session_id=?",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(kind)
        .bind(payload)
        .bind(&id)
        .execute(&mut db)
        .await?;
        let body = inspect_context(&fixture, &id, S::OK).await?;
        assert_eq!(body["state"], expected);
        if expected == "unavailable" {
            assert_eq!(body, empty);
        } else {
            let guard: Value = serde_json::from_str(payload)?;
            assert_eq!(
                body["estimated_input_units"],
                guard["estimated_input_units"]
            );
            assert!(body["source_units"].is_null() && body["actual_input_tokens"].is_null());
        }
    }
    // Rebuilding the startup index over historical malformed and oversized rows
    // must succeed, just as appending them on a fresh schema did.
    sqlx::query("REINDEX idx_runtime_context_attempt")
        .execute(&mut db)
        .await?;
    assert_eq!(inspect_context(&fixture, &id, S::OK).await?, empty);
    db.close().await?;
    fixture.stop().await?;
    let off = Fixture::build(None, false).await?;
    assert_eq!(
        off.get(caps, &[]).await?.1["features"]["session_context_read"],
        false
    );
    inspect_context(&off, &off.create_session().await?, S::NOT_FOUND).await?;
    off.stop().await
}
