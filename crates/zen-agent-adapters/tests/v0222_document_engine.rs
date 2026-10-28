#[path = "support/document_candidate.rs"]
mod sealed;
#[path = "support/document_bundle.rs"]
mod support;
use async_trait::async_trait;
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::{
    document_delivery::engine::DocumentEngineAdapter, FilesystemWorkspaceOutputBroker,
};
use zen_agent_domain::{document_delivery::*, mobile_access::*, *};
use zen_agent_ports::{document_delivery::*, WorkspaceOutputApplyPort};

struct Execution {
    identity: DocumentEngineIdentity,
    candidate: Mutex<Option<BrokeredOutputCandidateEvidence>>,
    broker: Arc<FilesystemWorkspaceOutputBroker>,
    starts: AtomicUsize,
    discards: AtomicUsize,
    fail_discard: bool,
    cancel_on_result: bool,
}
#[async_trait]
impl DocumentExecutionPort for Execution {
    fn identity(&self) -> AccessResult<DocumentEngineIdentity> {
        Ok(self.identity.clone())
    }
    async fn execute(
        &self,
        _input: DocumentEngineInput,
        cancellation: CancellationToken,
    ) -> AccessResult<DocumentExecutionOutcome> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        if self.cancel_on_result {
            cancellation.cancel();
        }
        Ok(DocumentExecutionOutcome::Candidate(
            self.candidate.lock().unwrap().take().unwrap(),
        ))
    }
    async fn discard(&self, c: &BrokeredOutputCandidateEvidence) -> AccessResult<()> {
        self.discards.fetch_add(1, Ordering::SeqCst);
        if self.fail_discard {
            return Err(AccessError::new("cleanup_failed", 503, false));
        }
        self.broker
            .discard(c)
            .await
            .map_err(|_| AccessError::new("cleanup_failed", 503, false))
    }
}
fn fixture(
    input: &DocumentEngineInput,
    files: BTreeMap<String, Vec<u8>>,
    fail_discard: bool,
    cancel_on_result: bool,
) -> (
    tempfile::TempDir,
    Arc<Execution>,
    DocumentEngineAdapter,
    std::path::PathBuf,
) {
    let directory = tempfile::tempdir().unwrap();
    let (broker, candidate, path) = sealed::stage(directory.path(), files);
    let broker = Arc::new(broker);
    let execution = Arc::new(Execution {
        identity: input.engine.clone(),
        candidate: Mutex::new(Some(candidate)),
        broker: broker.clone(),
        starts: AtomicUsize::new(0),
        discards: AtomicUsize::new(0),
        fail_discard,
        cancel_on_result,
    });
    let engine = DocumentEngineAdapter::new(execution.clone(), broker);
    (directory, execution, engine, path)
}
#[test]
fn a_png_with_valid_header_tail_and_rehashed_corrupt_pixels_is_rejected() {
    let input = support::input(&support::original());
    let bundle = support::bundle(&input);
    let mut pages = bundle.pages().to_vec();
    let mut manifest = bundle.manifest().clone();
    pages[0][45] ^= 0xff;
    manifest.files[1].sha256 = document_sha256(&pages[0]);
    assert!(DocumentBundle::new(&input, manifest, bundle.pdf().clone(), pages).is_err());
}
#[tokio::test]
async fn verified_bytes_survive_candidate_discard_after_exactly_one_worker_call() {
    let input = support::input(&support::original());
    let files = sealed::files(&support::bundle(&input));
    let (_d, e, engine, path) = fixture(&input, files, false, false);
    let outcome = engine
        .execute(input.clone(), CancellationToken::new())
        .await
        .unwrap();
    let DocumentEngineOutcome::Completed(bundle) = outcome else {
        panic!("must complete")
    };
    bundle.validate(&input).unwrap();
    assert!(!path.exists());
    assert_eq!(e.starts.load(Ordering::SeqCst), 1);
    assert_eq!(e.discards.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn bad_artifacts_never_publish_and_are_always_discarded() {
    for variant in 0..7 {
        let input = support::input(&support::original());
        let mut f = sealed::files(&support::bundle(&input));
        let mut m: serde_json::Value = serde_json::from_slice(&f["manifest.json"]).unwrap();
        match variant {
            0 => {
                f.remove("report.pdf");
            }
            1 => {
                let p = f.get_mut("page-001.png").unwrap();
                p[45] ^= 0xff;
                m["files"][1]["sha256"] = document_sha256(p).into();
            }
            2 => {
                m["files"][1]["width"] = 1601.into();
            }
            3 => {
                f.remove("page-001.png");
            }
            4 => m["files"][0]["sha256"] = "f".repeat(64).into(),
            5 => m["engine"]["font_regular_sha256"] = "f".repeat(64).into(),
            _ => m["page_count"] = 2.into(),
        }
        f.insert("manifest.json".into(), serde_json::to_vec(&m).unwrap());
        let (_d, e, engine, path) = fixture(&input, f, false, false);
        let result = engine
            .execute(input, CancellationToken::new())
            .await
            .unwrap();
        assert!(
            matches!(
                result,
                DocumentEngineOutcome::Stopped {
                    phase: DocumentExportPhase::Failed,
                    execution_blocked: false,
                    ..
                }
            ),
            "variant {variant}: {result:?}"
        );
        assert!(!path.exists());
        assert_eq!(e.starts.load(Ordering::SeqCst), 1);
        assert_eq!(e.discards.load(Ordering::SeqCst), 1);
    }
}
#[tokio::test]
async fn handled_render_failure_retains_verified_pdf_fact_without_publishing() {
    let input = support::input(&support::original());
    let mut files = sealed::files(&support::bundle(&input));
    files.remove("page-001.png");
    let mut m: serde_json::Value = serde_json::from_slice(&files["manifest.json"]).unwrap();
    m["render_status"] = "failed".into();
    m["error_code"] = "pdf_render_failed".into();
    m["files"].as_array_mut().unwrap().pop();
    files.insert("manifest.json".into(), serde_json::to_vec(&m).unwrap());
    let (_d, e, engine, path) = fixture(&input, files, false, false);
    let result = engine
        .execute(input, CancellationToken::new())
        .await
        .unwrap();
    assert!(matches!(
        result,
        DocumentEngineOutcome::Stopped {
            phase: DocumentExportPhase::Failed,
            export_status: DocumentStageStatus::Succeeded,
            render_status: DocumentStageStatus::Failed,
            ..
        }
    ));
    assert!(!path.exists());
    assert_eq!(e.discards.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn unproven_discard_blocks_execution_and_cancelled_result_never_publishes() {
    for fail_discard in [false, true] {
        let input = support::input(&support::original());
        let (_d, e, engine, path) = fixture(
            &input,
            sealed::files(&support::bundle(&input)),
            fail_discard,
            !fail_discard,
        );
        let result = engine
            .execute(input, CancellationToken::new())
            .await
            .unwrap();
        assert!(
            matches!(result,DocumentEngineOutcome::Stopped{execution_blocked,..} if execution_blocked==fail_discard)
        );
        assert_eq!(e.discards.load(Ordering::SeqCst), 1);
        assert_eq!(path.exists(), fail_discard);
    }
}
#[tokio::test]
async fn cancellation_and_identity_drift_are_rejected_before_worker_dispatch() {
    for cancelled in [false, true] {
        let mut input = support::input(&support::original());
        let (_d, e, engine, _path) = fixture(
            &input,
            sealed::files(&support::bundle(&input)),
            false,
            false,
        );
        let token = CancellationToken::new();
        if cancelled {
            token.cancel();
        } else {
            input.engine.font_bold_sha256 = "f".repeat(64);
        }
        let result = engine.execute(input, token).await;
        assert!(!matches!(result, Ok(DocumentEngineOutcome::Completed(_))));
        assert_eq!(e.starts.load(Ordering::SeqCst), 0);
        assert_eq!(e.discards.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn fully_decodable_pages_cannot_exceed_the_aggregate_budget() {
    let input = support::input(&support::original());
    let bundle = support::bundle(&input);
    let original = &bundle.pages()[0];
    let mut png = original[..original.len() - 12].to_vec();
    let mut text = b"memo\0".to_vec();
    text.resize(900_000, b'a');
    png.extend((text.len() as u32).to_be_bytes());
    png.extend(b"tEXt");
    png.extend(&text);
    let mut crc = 0xffff_ffffu32;
    for byte in b"tEXt".iter().chain(&text) {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb88320 } else { 0 };
        }
    }
    png.extend((!crc).to_be_bytes());
    png.extend(&original[original.len() - 12..]);
    assert_eq!(document_png_dimensions(&png).unwrap(), (1, 1));
    let mut manifest = bundle.manifest().clone();
    manifest.page_count = 20;
    manifest.files.truncate(1);
    for page in 1..=20 {
        manifest.files.push(DocumentManifestFile {
            name: format!("page-{page:03}.png"),
            mime: "image/png".into(),
            bytes: png.len() as u64,
            sha256: document_sha256(&png),
            width: Some(1),
            height: Some(1),
        });
    }
    assert!(DocumentBundle::new(&input, manifest, bundle.pdf().clone(), vec![png; 20]).is_err());
}

#[tokio::test]
async fn failure_claims_with_unverified_pdf_or_illegal_stages_are_rejected() {
    for variant in 0..4 {
        let input = support::input(&support::original());
        let mut files = sealed::files(&support::bundle(&input));
        files.remove("page-001.png");
        let mut m: serde_json::Value = serde_json::from_slice(&files["manifest.json"]).unwrap();
        m["render_status"] = "failed".into();
        m["error_code"] = "pdf_render_failed".into();
        m["files"].as_array_mut().unwrap().pop();
        match variant {
            0 => {
                files.insert("report.pdf".into(), b"broken".to_vec());
            }
            1 => m["files"][0]["sha256"] = "f".repeat(64).into(),
            2 => m["render_status"] = "running".into(),
            _ => m["error_code"] = "internal-path-or-user-text".into(),
        };
        files.insert("manifest.json".into(), serde_json::to_vec(&m).unwrap());
        let (_d, e, engine, path) = fixture(&input, files, false, false);
        let result = engine
            .execute(input, CancellationToken::new())
            .await
            .unwrap();
        assert!(matches!(
            result,
            DocumentEngineOutcome::Stopped {
                phase: DocumentExportPhase::Failed,
                export_status: DocumentStageStatus::Failed,
                ..
            }
        ));
        assert!(!path.exists());
        assert_eq!(e.discards.load(Ordering::SeqCst), 1);
    }
}

struct Waiting {
    identity: DocumentEngineIdentity,
    approval: DocumentApproval,
    admits: AtomicUsize,
}
#[async_trait]
impl DocumentExecutionPort for Waiting {
    fn identity(&self) -> AccessResult<DocumentEngineIdentity> {
        Ok(self.identity.clone())
    }
    async fn execute(
        &self,
        _: DocumentEngineInput,
        _: CancellationToken,
    ) -> AccessResult<DocumentExecutionOutcome> {
        self.admits.fetch_add(1, Ordering::SeqCst);
        Ok(DocumentExecutionOutcome::AwaitingApproval(
            self.approval.clone(),
        ))
    }
    async fn discard(&self, _: &BrokeredOutputCandidateEvidence) -> AccessResult<()> {
        panic!("waiting has no candidate")
    }
}
#[async_trait]
impl DocumentBundleReadPort for Waiting {
    async fn read_sealed(
        &self,
        _: &BrokeredOutputCandidateEvidence,
        _: &DocumentEngineInput,
    ) -> AccessResult<DocumentBundle> {
        panic!("waiting must not read artifacts")
    }
}
#[tokio::test]
async fn approval_waiting_preserves_original_authority_without_artifact_work() {
    let input = support::input(&support::original());
    let waiting = Arc::new(Waiting {
        identity: input.engine.clone(),
        approval: DocumentApproval {
            request_id: uuid::Uuid::new_v4().to_string(),
            plan_digest: "a".repeat(64),
            expires_at: time::OffsetDateTime::now_utc() + time::Duration::seconds(600),
        },
        admits: AtomicUsize::new(0),
    });
    let engine = DocumentEngineAdapter::new(waiting.clone(), waiting.clone());
    for _ in 0..2 {
        let outcome = engine
            .execute(input.clone(), CancellationToken::new())
            .await
            .unwrap();
        assert!(
            matches!(outcome,DocumentEngineOutcome::AwaitingApproval(a) if a == waiting.approval)
        );
    }
    assert_eq!(waiting.admits.load(Ordering::SeqCst), 2);
}
