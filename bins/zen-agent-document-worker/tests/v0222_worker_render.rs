mod support;
use std::{path::Path, sync::Mutex};
use zen_agent_document_worker::{contract::*, render::*};
use zen_agent_domain::document_delivery::*;
struct Runner {
    calls: Mutex<Vec<Tool>>,
    fail: Option<Tool>,
    omit_png: bool,
}
impl ToolRunner for Runner {
    fn run(&self, tool: Tool, scratch: &Path, out: &Path) -> WorkerResult<ToolOutput> {
        self.calls.lock().unwrap().push(tool);
        if self.fail == Some(tool) {
            return Err(WorkerError::PdfRenderFailed);
        }
        let stdout=match tool {
            Tool::Compile=>{let text=std::fs::read_to_string(scratch.join("report.json")).unwrap();assert!(text.contains("#read"));std::fs::write(out.join("report.pdf"),b"%PDF-1.7\nfixture\n%%EOF").unwrap();String::new()},
            Tool::PdfInfo=>"Pages: 1\nEncrypted: no\nForm: none\nJavaScript: no\nPage size: 595.276 x 841.89 pts (A4)\nPage rot: 0\n".into(),
            Tool::PdfFonts=>"name type encoding emb sub uni object ID\n--- --- --- --- --- --- --- --\nABCDEF+NotoSansCJKsc-Regular-Identity-H CID Type 0C Identity-H yes yes yes 34 0\n".into(),
            Tool::PdfText=>"中文资料分析报告\n事实与证据。#read(\"/etc/passwd\") 仅为文字。\n\n1\n\n\u{c}".into(),
            Tool::Raster(page)=>{if !self.omit_png {let file=std::fs::File::create(out.join(format!("page-{page:03}.png"))).unwrap();let mut encoder=png::Encoder::new(file,1,1);encoder.set_color(png::ColorType::Rgb);let mut writer=encoder.write_header().unwrap();writer.write_image_data(&[255,255,255]).unwrap();}String::new()},
        };
        Ok(ToolOutput {
            stdout: stdout.into_bytes(),
            stderr: Vec::new(),
        })
    }
}
#[test]
fn successful_pipeline_renders_the_pdf_once_and_validates_manifest() {
    let scratch = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let runner = Runner {
        calls: Mutex::new(Vec::new()),
        fail: None,
        omit_png: false,
    };
    let input = support::input();
    let m = render(&input, scratch.path(), out.path(), &runner).unwrap();
    assert_eq!(m.page_count, 1);
    assert_eq!(m.files.len(), 2);
    assert_eq!(
        *runner.calls.lock().unwrap(),
        vec![
            Tool::Compile,
            Tool::PdfInfo,
            Tool::PdfFonts,
            Tool::PdfText,
            Tool::Raster(1)
        ]
    );
    let b = DocumentBundle::new(
        &input,
        m,
        std::fs::read(out.path().join("report.pdf")).unwrap(),
        vec![std::fs::read(out.path().join("page-001.png")).unwrap()],
    )
    .unwrap();
    b.validate(&input).unwrap();
}
#[test]
fn converter_failure_and_missing_preview_never_report_success() {
    for (fail, omit) in [
        (Some(Tool::Compile), false),
        (Some(Tool::Raster(1)), false),
        (None, true),
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        let runner = Runner {
            calls: Mutex::new(Vec::new()),
            fail,
            omit_png: omit,
        };
        let result = render(&support::input(), scratch.path(), out.path(), &runner);
        assert!(result.is_err());
        let manifest: DocumentWorkerManifest =
            serde_json::from_slice(&std::fs::read(out.path().join("manifest.json")).unwrap())
                .unwrap();
        if fail == Some(Tool::Compile) {
            assert_eq!(manifest.export_status, DocumentStageStatus::Failed);
            assert!(manifest.files.is_empty());
        } else {
            assert_eq!(manifest.export_status, DocumentStageStatus::Succeeded);
            assert_eq!(manifest.render_status, DocumentStageStatus::Failed);
            assert_eq!(manifest.files[0].name, "report.pdf");
        }
        assert!(manifest.error_code.is_some());
    }
}

struct PartialFailure;
impl ToolRunner for PartialFailure {
    fn run(&self, tool: Tool, scratch: &Path, out: &Path) -> WorkerResult<ToolOutput> {
        if let Tool::Raster(page) = tool {
            std::fs::write(out.join(format!("page-{page:03}.png")), b"partial").unwrap();
            return Err(WorkerError::PdfRenderFailed);
        }
        Runner {
            calls: Mutex::new(Vec::new()),
            fail: None,
            omit_png: false,
        }
        .run(tool, scratch, out)
    }
}
#[test]
fn handled_failure_removes_unvalidated_partial_files_and_preserves_verified_pdf() {
    let scratch = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let input = support::input();
    assert!(render(&input, scratch.path(), out.path(), &PartialFailure).is_err());
    assert!(!out.path().join("page-001.png").exists());
    let manifest: DocumentWorkerManifest =
        serde_json::from_slice(&std::fs::read(out.path().join("manifest.json")).unwrap()).unwrap();
    let result = DocumentSealedOutcome::new(
        &input,
        manifest,
        Some(std::fs::read(out.path().join("report.pdf")).unwrap()),
        vec![],
    )
    .unwrap();
    assert!(matches!(
        result,
        DocumentSealedOutcome::Failed {
            export_status: DocumentStageStatus::Succeeded,
            render_status: DocumentStageStatus::Failed,
            ..
        }
    ));
}
