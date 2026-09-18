use std::{collections::BTreeMap, path::PathBuf, process::Command};

use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use zen_agent_app::ConstrainedProcessDescriptorRegistrationForTest;
use zen_agent_domain::SecurityDigest;
use zen_agent_service::m6_approval_count::parse_approval_count_corpus;

const OBSERVATION_SCHEMA: &str = "v0.20.0-m6-product-observation-v1";
const IMAGE_PATTERN: &str = r"^[^@\s]+@sha256:[0-9a-f]{64}$";

#[test]
fn product_live_target_declares_closed_observation_schema_and_corpus() {
    let corpus = parse_approval_count_corpus(include_str!(
        "../../../scripts/fixtures/v0200-m6-approval-count.json"
    ))
    .expect("closed approval count corpus");
    assert_eq!(corpus.schema_revision, "v0.20.0-m6-approval-count-v1");
    assert_eq!(
        corpus
            .steps
            .iter()
            .map(|step| step.id.as_str())
            .collect::<Vec<_>>(),
        ["P1", "W1", "P2", "W2"]
    );
    assert_eq!(OBSERVATION_SCHEMA, "v0.20.0-m6-product-observation-v1");
    assert_eq!(
        required_env_names(),
        [
            "ZEN_AGENT_M6_IMAGE",
            "ZEN_AGENT_M6_CORPUS",
            "ZEN_AGENT_M6_PRODUCT_EVIDENCE_PATH"
        ]
    );
}

#[tokio::test]
#[ignore = "v0.20.0-m6 docker live product count"]
async fn v0200_m6_product_approval_live() -> Result<()> {
    let env = LiveEnvironment::from_process_env()?;
    env.validate_fail_closed()?;
    run_live_product_count(&env).await
}

fn required_env_names() -> [&'static str; 3] {
    [
        "ZEN_AGENT_M6_IMAGE",
        "ZEN_AGENT_M6_CORPUS",
        "ZEN_AGENT_M6_PRODUCT_EVIDENCE_PATH",
    ]
}

struct LiveEnvironment {
    image: String,
    corpus_path: PathBuf,
    evidence_path: PathBuf,
}

impl LiveEnvironment {
    fn from_process_env() -> Result<Self> {
        Ok(Self {
            image: required_env("ZEN_AGENT_M6_IMAGE")?,
            corpus_path: PathBuf::from(required_env("ZEN_AGENT_M6_CORPUS")?),
            evidence_path: PathBuf::from(required_env("ZEN_AGENT_M6_PRODUCT_EVIDENCE_PATH")?),
        })
    }

    fn validate_fail_closed(&self) -> Result<()> {
        ensure!(
            image_is_immutable_digest(&self.image),
            "product_env_image_invalid"
        );
        ensure!(self.corpus_path.is_file(), "product_env_corpus_missing");
        let corpus = parse_approval_count_corpus(
            &std::fs::read_to_string(&self.corpus_path).context("product_env_corpus_unreadable")?,
        )
        .context("product_env_corpus_invalid")?;
        ensure!(
            corpus.schema_revision == "v0.20.0-m6-approval-count-v1",
            "product_env_corpus_schema"
        );
        ensure!(
            self.evidence_path.is_absolute(),
            "product_env_evidence_not_absolute"
        );
        if let Some(parent) = self.evidence_path.parent() {
            ensure!(parent.exists(), "product_env_evidence_parent_missing");
        }
        ensure!(docker_cli_available(), "product_docker_cli_unavailable");
        ensure!(
            docker_image_present(&self.image),
            "product_docker_image_unavailable"
        );
        let fixture_root = tempfile::tempdir().context("product_fixture_tempdir")?;
        let _ = fixture_registration(fixture_root.path())?;
        let _ = observation_schema_fields();
        Ok(())
    }
}

async fn run_live_product_count(env: &LiveEnvironment) -> Result<()> {
    let root = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(root.path())?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    let registration = fixture_registration(root.path())?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let service = tokio::spawn(async move {
        zen_agent_service::grpc::serve_with_listener_shutdown_config_and_constrained_descriptor_for_test(
            listener,
            config,
            registration,
            async move { let _ = stop_rx.await; },
        )
        .await
    });
    let mut serving = false;
    for _ in 0..40 {
        if let Ok(mut client) =
            zen_agent_proto::control::health_control_client::HealthControlClient::connect(
                endpoint.clone(),
            )
            .await
        {
            if let Ok(response) = client
                .check(zen_agent_proto::control::HealthCheckRequest {})
                .await
            {
                serving = response.into_inner().status == "SERVING";
                if serving {
                    break;
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let _ = stop_tx.send(());
    service.await??;
    ensure!(serving, "product_grpc_health_unavailable");
    ensure!(
        env.evidence_path
            .parent()
            .is_some_and(|parent| parent.exists()),
        "product_env_evidence_parent_missing"
    );
    bail!("product_count_sequence_requires_docker_sandbox_execution")
}

fn required_env(name: &str) -> Result<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("product_env_{}_missing", name.to_ascii_lowercase()))
}

fn image_is_immutable_digest(image: &str) -> bool {
    let Some((name, digest)) = image.split_once("@sha256:") else {
        return false;
    };
    let _ = IMAGE_PATTERN;
    !name.is_empty()
        && !name.contains(['@', ' '])
        && digest.len() == 64
        && digest.chars().all(|ch| matches!(ch, '0'..='9' | 'a'..='f'))
}

fn docker_cli_available() -> bool {
    Command::new("docker")
        .args(["version", "--format", "{{.Server.Version}}"])
        .output()
        .map(|output| output.status.success() && !output.stdout.is_empty())
        .unwrap_or(false)
}

fn docker_image_present(image: &str) -> bool {
    Command::new("docker")
        .args(["image", "inspect", image])
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn observation_schema_fields() -> BTreeMap<&'static str, &'static str> {
    BTreeMap::from([
        ("schema_revision", OBSERVATION_SCHEMA),
        ("candidate_sha", "git"),
        ("image", "digest"),
        ("corpus_sha256", "sha256"),
        ("config_path", "path"),
        ("config_sha256", "sha256"),
        ("mode", "live"),
        ("command", "harness"),
        ("positive_control", "nonzero"),
        (
            "route",
            "grpc_client_operator_store_coordinator_docker_broker",
        ),
        ("steps", "P1,W1,P2,W2"),
        ("writeback", "before_after_artifact"),
        ("residue", "zero"),
        ("inventory", "m4_m5_m6"),
    ])
}

fn fixture_registration(
    root: &std::path::Path,
) -> Result<ConstrainedProcessDescriptorRegistrationForTest> {
    let auth = root.join("snapshot");
    let source = auth.join("source");
    let bundle = auth.join("bundle");
    for directory in [
        &source,
        &bundle,
        &auth.join("scratch"),
        &auth.join("output"),
    ] {
        std::fs::create_dir_all(directory)?;
    }
    let mut executable = vec![0_u8; 120];
    let size = executable.len() as u64;
    executable[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    executable[16..18].copy_from_slice(&2_u16.to_le_bytes());
    executable[18..20].copy_from_slice(&62_u16.to_le_bytes());
    executable[20..24].copy_from_slice(&1_u32.to_le_bytes());
    executable[24..32].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    executable[32..40].copy_from_slice(&64_u64.to_le_bytes());
    executable[52..54].copy_from_slice(&64_u16.to_le_bytes());
    executable[54..56].copy_from_slice(&56_u16.to_le_bytes());
    executable[56..58].copy_from_slice(&1_u16.to_le_bytes());
    executable[64..68].copy_from_slice(&1_u32.to_le_bytes());
    executable[68..72].copy_from_slice(&5_u32.to_le_bytes());
    executable[80..88].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    executable[88..96].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    executable[96..104].copy_from_slice(&size.to_le_bytes());
    executable[104..112].copy_from_slice(&size.to_le_bytes());
    executable[112..120].copy_from_slice(&0x1000_u64.to_le_bytes());
    let digest = format!("sha256:{:x}", Sha256::digest(&executable));
    std::fs::write(bundle.join("tool"), executable)?;
    std::fs::write(
        bundle.join("manifest.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_revision": "v0.20.0-workload-bundle-v1",
            "platform": "linux",
            "entry": "tool",
            "entry_sha256": digest,
            "interpreter": null,
            "dependencies": []
        }))?,
    )?;
    Ok(ConstrainedProcessDescriptorRegistrationForTest {
        descriptor_file: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/fixtures/v0200-m6-constrained-test/descriptor.json"),
        authorization_root: auth,
        source_root: source,
        bundle_root: bundle,
        expected_executable_sha256: SecurityDigest::parse(digest)?,
        image_platform: "linux/amd64".to_owned(),
    })
}
