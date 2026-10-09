use std::{io::Read, path::Path};

use anyhow::{ensure, Result};
mod query;
mod result;
pub use query::query_at;
pub use result::encode_reply;

#[derive(Debug, serde::Serialize)]
pub struct PrimitiveProbe {
    pub head: String,
    pub log: Vec<String>,
    pub head_text: String,
    pub staged_diff: String,
    pub working_diff: String,
    pub staged_paths: Vec<String>,
    pub working_paths: Vec<String>,
}

/// Candidate packaging probe for a private, synthetic notes.txt fixture only.
pub fn probe_fixture_primitives(root: &Path) -> Result<PrimitiveProbe> {
    let repository = open_snapshot_repository(root)?;
    let head = repository.head_id()?.to_string();
    let log = repository
        .head_id()?
        .ancestors()
        .use_commit_graph(false)
        .all()?
        .take(20)
        .map(|item| item.map(|info| info.id.to_string()))
        .collect::<gix::Result<Vec<_>>>()?;
    let tree = repository.head_commit()?.tree()?;
    let head_entry = tree
        .lookup_entry_by_path("notes.txt")?
        .ok_or_else(|| anyhow::anyhow!("git.probe.fixture_missing"))?;
    let head_text = probe_blob(&repository, head_entry.object_id())?;
    let index = repository.index()?;
    let staged_entry = index
        .entry_by_path("notes.txt".into())
        .ok_or_else(|| anyhow::anyhow!("git.probe.fixture_missing"))?;
    let staged_text = probe_blob(&repository, staged_entry.id)?;
    let mut working_bytes = Vec::new();
    std::fs::File::open(root.join("notes.txt"))?
        .take(4097)
        .read_to_end(&mut working_bytes)?;
    ensure!(working_bytes.len() <= 4096, "git.probe.fixture_budget");
    let working_text = String::from_utf8(working_bytes)?;
    let render = |before: &str, after: &str| -> Result<String> {
        let input = gix::diff::blob::InternedInput::new(before, after);
        let diff = gix::diff::blob::diff_with_slider_heuristics(
            gix::diff::blob::Algorithm::Histogram,
            &input,
        );
        Ok(gix::diff::blob::UnifiedDiff::new(
            &diff,
            &input,
            gix::diff::blob::unified_diff::ConsumeBinaryHunk::new(String::new(), "\n"),
            Default::default(),
        )
        .consume()?)
    };
    let mut staged_paths = Vec::new();
    let mut working_paths = Vec::new();
    let changes = repository
        .status(gix::progress::Discard)?
        .index_worktree_submodules(None)
        .index_worktree_rewrites(None)
        .tree_index_track_renames(gix::status::tree_index::TrackRenames::Disabled)
        .untracked_files(gix::status::UntrackedFiles::Files)
        .into_iter(Vec::<gix::bstr::BString>::new())?;
    for (count, item) in changes.enumerate() {
        ensure!(count < 10_000, "git.probe.fixture_budget");
        match item? {
            gix::status::Item::TreeIndex(item) => staged_paths.push(item.location().to_string()),
            gix::status::Item::IndexWorktree(item) if item.summary().is_some() => {
                working_paths.push(item.rela_path().to_string())
            }
            _ => {}
        }
    }
    staged_paths.sort();
    working_paths.sort();
    Ok(PrimitiveProbe {
        head,
        log,
        staged_diff: render(&head_text, &staged_text)?,
        working_diff: render(&staged_text, &working_text)?,
        head_text,
        staged_paths,
        working_paths,
    })
}

fn probe_blob(repository: &gix::Repository, id: gix::ObjectId) -> Result<String> {
    ensure!(
        repository.find_header(id)?.size() <= 4096,
        "git.probe.fixture_budget"
    );
    let object = repository.find_blob(id)?;
    ensure!(object.data.len() <= 4096, "git.probe.fixture_budget");
    Ok(std::str::from_utf8(&object.data)?.to_owned())
}

/// Opens an already isolated ordinary repository. Snapshot admission is a separate gate.
pub fn open_snapshot_repository(root: &Path) -> Result<gix::Repository> {
    let repository = gix::open::Options::isolated()
        .strict_config(true)
        .open(root.join(".git"))?;
    Ok(repository.to_thread_local())
}
