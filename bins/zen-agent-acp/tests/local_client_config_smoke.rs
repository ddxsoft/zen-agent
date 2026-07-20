use serde_json::{json, Value};
use std::{
    fs,
    panic::{catch_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
};
use url::Url;

const EXAMPLE_PATH: &str = "integrations/acp/zed.external-agent.example.json";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn example() -> Value {
    let path = workspace_root().join(EXAMPLE_PATH);
    let raw = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    serde_json::from_str(&raw).expect("parse Zed external-agent example")
}

fn read_workspace(path: &str) -> String {
    fs::read_to_string(workspace_root().join(path))
        .unwrap_or_else(|error| panic!("read {path}: {error}"))
}

#[test]
fn zed_example_is_the_exact_local_custom_agent_contract() {
    let example = example();
    let servers = example["agent_servers"]
        .as_object()
        .expect("agent_servers object");
    assert_eq!(servers.len(), 1);

    let agent = servers.get("zen-agent").expect("zen-agent entry");
    assert_eq!(agent["type"], json!("custom"));
    assert_eq!(agent["command"], json!("zen-agent-acp"));
    assert_eq!(
        agent["args"],
        json!(["--endpoint", "http://127.0.0.1:50051"])
    );
    assert_eq!(agent["env"], json!({}));
    assert_eq!(agent.as_object().expect("agent object").len(), 4);
}

fn assert_panics(f: impl FnOnce()) {
    assert!(catch_unwind(AssertUnwindSafe(f)).is_err());
}

fn assert_safe_local_config(config: &Value) {
    let root = config.as_object().expect("root object");
    assert_eq!(root.len(), 1);
    let servers = root
        .get("agent_servers")
        .and_then(Value::as_object)
        .expect("agent_servers object");
    assert_eq!(servers.len(), 1);

    let agent = servers
        .get("zen-agent")
        .and_then(Value::as_object)
        .expect("zen-agent object");
    assert_eq!(agent.len(), 4);
    assert_eq!(agent.get("type"), Some(&json!("custom")));
    assert_eq!(agent.get("command"), Some(&json!("zen-agent-acp")));
    assert_eq!(
        agent.get("args"),
        Some(&json!(["--endpoint", "http://127.0.0.1:50051"]))
    );
    assert_eq!(agent.get("env"), Some(&json!({})));

    let endpoint = agent["args"][1].as_str().expect("endpoint argument");
    let endpoint = Url::parse(endpoint).expect("endpoint URL");
    assert_eq!(endpoint.scheme(), "http");
    assert_eq!(endpoint.host_str(), Some("127.0.0.1"));
    assert_eq!(endpoint.port(), Some(50051));
    assert!(endpoint.username().is_empty());
    assert!(endpoint.password().is_none());
    assert!(endpoint.query().is_none());
    assert!(endpoint.fragment().is_none());

    assert_no_forbidden_markers(config);
}

fn assert_no_forbidden_markers(value: &Value) {
    const FORBIDDEN: &[&str] = &[
        "cmd",
        "cmd.exe",
        "sh",
        "bash",
        "pwsh",
        "powershell",
        "$(",
        "$\u{7b}",
        "\u{60}",
        "%",
        "token",
        "api_key",
        "apikey",
        "authorization",
        "credential",
        "password",
        "private_key",
        "registry",
        "manifest",
        "agent.json",
        "icon.svg",
        "cwd",
        "pwd",
        "working_directory",
        "workdir",
    ];

    match value {
        Value::Object(values) => {
            for (key, value) in values {
                assert_no_forbidden_text(key, FORBIDDEN);
                assert_no_forbidden_markers(value);
            }
        }
        Value::Array(values) => {
            for value in values {
                assert_no_forbidden_markers(value);
            }
        }
        Value::String(value) => assert_no_forbidden_text(value, FORBIDDEN),
        _ => {}
    }
}

fn assert_no_forbidden_text(value: &str, forbidden: &[&str]) {
    let normalized = value.to_ascii_lowercase();
    for marker in forbidden {
        assert!(
            !normalized.contains(marker),
            "unsafe local configuration marker: {marker}"
        );
    }
}

#[test]
fn zed_example_rejects_shell_secret_registry_and_cwd_escape_shapes() {
    let valid = example();
    assert_safe_local_config(&valid);

    let mut shell = valid.clone();
    shell["agent_servers"]["zen-agent"]["command"] = json!("pwsh");
    assert_panics(|| assert_safe_local_config(&shell));

    let mut interpolation = valid.clone();
    interpolation["agent_servers"]["zen-agent"]["args"] =
        json!(["--endpoint", "$(ZEN_AGENT_ENDPOINT)"]);
    assert_panics(|| assert_safe_local_config(&interpolation));

    let mut secret = valid.clone();
    secret["agent_servers"]["zen-agent"]["env"] = json!({"API_KEY": "not-a-secret"});
    assert_panics(|| assert_safe_local_config(&secret));

    let mut remote = valid.clone();
    remote["agent_servers"]["zen-agent"]["args"] =
        json!(["--endpoint", "https://service.example.test:50051"]);
    assert_panics(|| assert_safe_local_config(&remote));

    let mut registry = valid.clone();
    registry["agent_servers"]["zen-agent"]["registry"] = json!("acp_registry");
    assert_panics(|| assert_safe_local_config(&registry));

    let mut cwd_override = valid.clone();
    cwd_override["agent_servers"]["zen-agent"]["env"] =
        json!({"PWD": "E:/outside-authorized-root"});
    assert_panics(|| assert_safe_local_config(&cwd_override));
}

#[test]
fn local_readme_describes_safe_zed_new_thread_setup() {
    let readme = read_workspace("integrations/acp/README.md");

    for heading in [
        "# Zen Agent ACP local editor integration",
        "## Prerequisites",
        "## Configure Zed",
        "## Verify a new thread",
        "## Diagnostics",
        "## Rollback",
    ] {
        assert!(
            readme.contains(heading),
            "missing README heading: {heading}"
        );
    }

    for required_text in [
        "zen-agent-service",
        "zen-agent-acp",
        "--endpoint",
        "http://127.0.0.1:50051",
        "PATH",
        "Add Custom Agent",
        "agent_servers",
        "session/new.cwd",
        "mcpServers",
        "dev: open acp logs",
        "not a public ACP Registry manifest",
        "ZEN_AGENT_ENDPOINT",
        "session/list",
        "session/load",
    ] {
        assert!(
            readme.contains(required_text),
            "missing README guidance: {required_text}"
        );
    }
}
