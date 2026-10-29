use anyhow::{anyhow, ensure, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::Read,
    path::{Component, Path, PathBuf},
};
use zen_agent_domain::{is_lower_hex, EmbeddingIdentity};

#[derive(Deserialize)]
struct Artifact {
    path: String,
    sha256: String,
}
#[derive(Deserialize)]
struct Runtime {
    platform: String,
    files: Vec<Artifact>,
}
#[derive(Deserialize)]
struct Manifest {
    model_id: String,
    revision: String,
    dimension: u16,
    max_tokens: u16,
    query_prefix: String,
    passage_prefix: String,
    body_window_tokens: u16,
    overlap_tokens: u16,
    max_windows_per_record: u16,
    onnxruntime_version: String,
    intra_op_threads: u16,
    execution_provider: String,
    artifacts: Vec<Artifact>,
    runtime_archives: Vec<Runtime>,
}
pub(super) fn sha256(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path).map_err(|_| anyhow!("semantic.artifact_missing"))?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let n = file
            .read(&mut buffer)
            .map_err(|_| anyhow!("semantic.artifact_unreadable"))?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn verify(root: &Path, file: &Artifact) -> Result<()> {
    ensure!(
        !file.path.is_empty()
            && !file.path.contains('\\')
            && Path::new(&file.path)
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
            && is_lower_hex(&file.sha256, 64),
        "semantic.artifact_path_invalid"
    );
    let path = root.join(&file.path);
    let metadata =
        std::fs::symlink_metadata(&path).map_err(|_| anyhow!("semantic.artifact_missing"))?;
    ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "semantic.artifact_path_invalid"
    );
    ensure!(
        path.canonicalize()?.starts_with(root),
        "semantic.artifact_path_invalid"
    );
    ensure!(
        sha256(&path)? == file.sha256,
        "semantic.artifact_digest_mismatch"
    );
    Ok(())
}
pub(super) struct VerifiedModel {
    pub identity: EmbeddingIdentity,
    pub root: PathBuf,
    pub library: PathBuf,
}
pub(super) fn verify_model(root: &Path, manifest: &Path) -> Result<VerifiedModel> {
    ensure!(
        !root.to_string_lossy().contains("://") && !manifest.to_string_lossy().contains("://"),
        "semantic.configuration_invalid"
    );
    let raw = std::fs::read(manifest).map_err(|_| anyhow!("semantic.manifest_missing"))?;
    ensure!(raw.len() <= 64 * 1024, "semantic.manifest_invalid");
    let manifest: Manifest =
        serde_json::from_slice(&raw).map_err(|_| anyhow!("semantic.manifest_invalid"))?;
    ensure!(
        manifest.model_id == "intfloat/multilingual-e5-small"
            && manifest.dimension == 384
            && manifest.max_tokens == 512
            && manifest.query_prefix == "query: "
            && manifest.passage_prefix == "passage: "
            && manifest.body_window_tokens == 448
            && manifest.overlap_tokens == 32
            && manifest.max_windows_per_record == 16
            && manifest.onnxruntime_version == "1.22.0"
            && manifest.intra_op_threads == 2
            && manifest.execution_provider == "CPU",
        "semantic.manifest_incompatible"
    );
    ensure!(
        manifest.artifacts.len() <= 16 && manifest.runtime_archives.len() <= 8,
        "semantic.manifest_invalid"
    );
    let root = root
        .canonicalize()
        .map_err(|_| anyhow!("semantic.artifact_missing"))?;
    let mut names = HashSet::new();
    for file in &manifest.artifacts {
        ensure!(
            names.insert(&file.path),
            "semantic.manifest_duplicate_artifact"
        );
        verify(&root, file)?;
    }
    let artifact_hash = |path: &str| {
        manifest
            .artifacts
            .iter()
            .find(|a| a.path == path)
            .map(|a| a.sha256.clone())
            .ok_or_else(|| anyhow!("semantic.manifest_incomplete"))
    };
    let identity = EmbeddingIdentity {
        model_id: manifest.model_id,
        model_revision: manifest.revision,
        weights_sha256: artifact_hash("model.onnx")?,
        tokenizer_sha256: artifact_hash("tokenizer.json")?,
        dimensions: 384,
        preprocessing_revision: 1,
        chunk_revision: 1,
        pooling_revision: 1,
        runtime_revision: "ort-1.22.0/ort-rc.10/tokenizers-0.22.2/adapter-1".into(),
    };
    identity.validate()?;
    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let runtime = manifest
        .runtime_archives
        .iter()
        .find(|r| r.platform == platform)
        .ok_or_else(|| anyhow!("semantic.runtime_platform_unsupported"))?;
    ensure!(runtime.files.len() <= 8, "semantic.manifest_invalid");
    for file in &runtime.files {
        verify(&root, file)?;
    }
    let library = runtime
        .files
        .iter()
        .find(|f| {
            f.path.ends_with("/onnxruntime.dll") || f.path.ends_with("/libonnxruntime.so.1.22.0")
        })
        .ok_or_else(|| anyhow!("semantic.runtime_missing"))?;
    Ok(VerifiedModel {
        library: root.join(&library.path).canonicalize()?,
        root,
        identity,
    })
}
