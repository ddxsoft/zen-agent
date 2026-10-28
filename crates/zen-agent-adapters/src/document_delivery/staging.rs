//! Reuses pinned, service-owned staging; never snapshots a user's workspace.
use crate::{
    filesystem_access::handles::PinnedWorkspace, sandbox::docker::snapshot,
    ReadonlyGitPrivateDirectory,
};
use anyhow::{ensure, Result};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zen_agent_domain::{document_delivery::*, SecurityDigest};

pub struct DocumentExecutionStaging {
    directory: ReadonlyGitPrivateDirectory,
}
impl DocumentExecutionStaging {
    pub fn prepare(
        parent: &Path,
        workload: &Path,
        worker_sha256: &str,
        input: &[u8],
    ) -> Result<Self> {
        let directory = ReadonlyGitPrivateDirectory::create(parent)?;
        let bundle = directory.create_directory("workload")?;
        directory.create_directory("input")?;
        document_workload_files(workload, worker_sha256, Some(&bundle))?;
        directory.write_document_input(input)?;
        Ok(Self { directory })
    }
    pub fn root(&self) -> &Path {
        self.directory.root()
    }
    pub fn bundle(&self) -> PathBuf {
        self.root().join("workload")
    }
    pub fn input_digest(&self) -> Result<SecurityDigest> {
        self.directory.revalidate()?;
        Ok(snapshot::digest_tree_bounded(&self.root().join("input"), 2, 65_536)?.0)
    }
    pub fn digest(&self) -> Result<SecurityDigest> {
        self.directory.revalidate()?;
        Ok(snapshot::digest_tree_bounded(self.root(), 8, DOCUMENT_EXECUTION_VIEW_MAX)?.0)
    }
}
pub fn document_workload_digest(workload: &Path, worker_sha256: &str) -> Result<String> {
    document_workload_files(workload, worker_sha256, None)
}
fn document_workload_files(
    source: &Path,
    worker_sha256: &str,
    destination: Option<&Path>,
) -> Result<String> {
    let pin = PinnedWorkspace::open(source)?;
    let mut manifest_sha = String::new();
    for (name, limit) in [
        ("manifest.json", 65_536),
        (
            "zen-agent-document-worker",
            DOCUMENT_EXECUTION_VIEW_MAX - 131_072,
        ),
    ] {
        let mut source_file = pin.open_regular(pin.root(), Path::new(name))?;
        let size = source_file.observation().size;
        ensure!(
            size > 0 && size <= limit,
            "document.workload.budget_exceeded"
        );
        let mut bytes = Vec::new();
        source_file
            .file_mut()
            .take(size + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == size,
            "document.workload.resource_changed"
        );
        source_file.verify_unchanged()?;
        let digest = document_sha256(&bytes);
        if name == "manifest.json" {
            manifest_sha = digest;
        } else {
            ensure!(
                digest == worker_sha256,
                "document.workload.resource_changed"
            );
        }
        if let Some(destination) = destination {
            let mut output = snapshot::create_private_file(&destination.join(name))?;
            output.write_all(&bytes)?;
            output.sync_all()?;
        }
    }
    Ok(manifest_sha)
}
