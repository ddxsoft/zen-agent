//! Fixed tools and literal JSON data. No shell, template evaluation, or caller-selected argv.
use crate::{
    contract::{WorkerError, WorkerResult},
    inspect::{font_report, pdf_body_text, pdf_metadata, png_dimensions},
};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use zen_agent_domain::document_delivery::*;
pub const TEMPLATE: &str = include_str!("../../../packaging/document/v0.22.2/report.typ");
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Compile,
    PdfInfo,
    PdfFonts,
    PdfText,
    Raster(u16),
}
pub struct ToolOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}
pub trait ToolRunner {
    fn run(&self, tool: Tool, scratch: &Path, output: &Path) -> WorkerResult<ToolOutput>;
}
fn bytes(path: &Path, limit: usize) -> WorkerResult<Vec<u8>> {
    let file = std::fs::File::open(path).map_err(|_| WorkerError::PdfExportFailed)?;
    if !file
        .metadata()
        .map_err(|_| WorkerError::PdfExportFailed)?
        .is_file()
    {
        return Err(WorkerError::PdfExportFailed);
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| WorkerError::PdfExportFailed)?;
    if bytes.is_empty() || bytes.len() > limit {
        return Err(WorkerError::OutputLimitExceeded);
    }
    Ok(bytes)
}
fn file(
    name: String,
    mime: &str,
    bytes: &[u8],
    dimensions: Option<(u32, u32)>,
) -> DocumentManifestFile {
    DocumentManifestFile {
        name,
        mime: mime.into(),
        bytes: bytes.len() as u64,
        sha256: document_sha256(bytes),
        width: dimensions.map(|d| d.0),
        height: dimensions.map(|d| d.1),
    }
}
fn text(output: ToolOutput) -> WorkerResult<String> {
    if !output.stderr.is_empty() || output.stdout.len() > 65536 {
        return Err(WorkerError::PdfExportFailed);
    }
    String::from_utf8(output.stdout).map_err(|_| WorkerError::PdfExportFailed)
}
fn normalized(value: &str) -> String {
    value.chars().filter(|c| !c.is_whitespace()).collect()
}
pub fn render(
    input: &DocumentEngineInput,
    scratch: &Path,
    output: &Path,
    runner: &dyn ToolRunner,
) -> WorkerResult<DocumentWorkerManifest> {
    input.validate().map_err(|_| WorkerError::InvalidInput)?;
    let mut manifest = DocumentWorkerManifest {
        schema_version: "zen-document-bundle-v1".into(),
        export_id: input.export_id.clone(),
        input_sha256: input.digest().map_err(|_| WorkerError::InvalidInput)?,
        engine: input.engine.clone(),
        export_status: DocumentStageStatus::Running,
        render_status: DocumentStageStatus::Pending,
        error_code: None,
        page_count: 0,
        files: Vec::new(),
    };
    let result = (|| -> WorkerResult<()> {
        if std::fs::read_dir(output)
            .map_err(|_| WorkerError::PdfExportFailed)?
            .next()
            .is_some()
        {
            return Err(WorkerError::InvalidInput);
        }
        let report: serde_json::Value =
            serde_json::from_str(&input.report_json).map_err(|_| WorkerError::InvalidInput)?;
        let sources: serde_json::Value =
            serde_json::from_str(&input.sources_json).map_err(|_| WorkerError::InvalidInput)?;
        std::fs::write(
            scratch.join("report.json"),
            serde_json::to_vec(&serde_json::json!({"report":report,"sources":sources}))
                .map_err(|_| WorkerError::InvalidInput)?,
        )
        .map_err(|_| WorkerError::PdfExportFailed)?;
        std::fs::write(scratch.join("report.typ"), TEMPLATE)
            .map_err(|_| WorkerError::PdfExportFailed)?;
        let compile = runner
            .run(Tool::Compile, scratch, output)
            .map_err(|_| WorkerError::PdfExportFailed)?;
        if !compile.stderr.is_empty() || !compile.stdout.is_empty() {
            return Err(WorkerError::PdfExportFailed);
        }
        let pdf = bytes(&output.join("report.pdf"), 8 * 1024 * 1024)?;
        if !pdf.starts_with(b"%PDF-") || !pdf.windows(5).any(|w| w == b"%%EOF") {
            return Err(WorkerError::PdfExportFailed);
        }
        manifest.page_count = pdf_metadata(&text(runner.run(Tool::PdfInfo, scratch, output)?)?)?;
        font_report(&text(runner.run(Tool::PdfFonts, scratch, output)?)?)?;
        let extracted = pdf_body_text(
            &text(runner.run(Tool::PdfText, scratch, output)?)?,
            manifest.page_count,
        )?;
        let report: ReportDocument =
            serde_json::from_str(&input.report_json).map_err(|_| WorkerError::InvalidInput)?;
        if !extracted.contains(&normalized(&report.title))
            || report
                .sections
                .iter()
                .flat_map(|s| &s.paragraphs)
                .any(|p| !extracted.contains(&normalized(&p.text)))
        {
            return Err(WorkerError::PdfExportFailed);
        }
        manifest
            .files
            .push(file("report.pdf".into(), "application/pdf", &pdf, None));
        manifest.export_status = DocumentStageStatus::Succeeded;
        manifest.render_status = DocumentStageStatus::Running;
        let mut pages = Vec::new();
        for page in 1..=manifest.page_count {
            let raster = runner
                .run(Tool::Raster(page), scratch, output)
                .map_err(|_| WorkerError::PdfRenderFailed)?;
            if !raster.stderr.is_empty() || !raster.stdout.is_empty() {
                return Err(WorkerError::PdfRenderFailed);
            }
            let name = format!("page-{page:03}.png");
            let png = bytes(&output.join(&name), 1024 * 1024)
                .map_err(|_| WorkerError::PdfRenderFailed)?;
            let dimensions = png_dimensions(&png)?;
            manifest
                .files
                .push(file(name, "image/png", &png, Some(dimensions)));
            pages.push(png);
        }
        manifest.render_status = DocumentStageStatus::Succeeded;
        DocumentBundle::new(input, manifest.clone(), pdf, pages)
            .map_err(|_| WorkerError::OutputLimitExceeded)?;
        let names = std::fs::read_dir(output)
            .map_err(|_| WorkerError::PdfRenderFailed)?
            .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| WorkerError::PdfRenderFailed)?;
        if names.len() != manifest.files.len()
            || names
                .iter()
                .any(|n| !manifest.files.iter().any(|f| &f.name == n))
        {
            return Err(WorkerError::PdfRenderFailed);
        }
        Ok(())
    })();
    if let Err(error) = result {
        manifest.error_code = Some(error.code().into());
        if manifest.export_status != DocumentStageStatus::Succeeded {
            manifest.export_status = DocumentStageStatus::Failed;
        } else {
            manifest.render_status = DocumentStageStatus::Failed;
        }
        // A converter may leave a truncated file before failing. Only the
        // verified prefix belongs in a handled-failure candidate.
        for name in std::iter::once("report.pdf".to_owned())
            .chain((1..=20).map(|page| format!("page-{page:03}.png")))
        {
            if !manifest.files.iter().any(|file| file.name == name) {
                match std::fs::remove_file(output.join(&name)) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => return Err(WorkerError::PdfExportFailed),
                }
            }
        }
    }
    let json = serde_json::to_vec(&manifest).map_err(|_| WorkerError::PdfExportFailed)?;
    if json.len() > 65536 {
        return Err(WorkerError::OutputLimitExceeded);
    }
    std::fs::write(output.join("manifest.json"), json).map_err(|_| WorkerError::PdfExportFailed)?;
    result.map(|_| manifest)
}

pub struct ProcessRunner {
    deadline: Instant,
    log_bytes: Arc<AtomicUsize>,
}
impl Default for ProcessRunner {
    fn default() -> Self {
        Self {
            deadline: Instant::now() + Duration::from_secs(30),
            log_bytes: Arc::new(AtomicUsize::new(0)),
        }
    }
}
fn terminate(child: &mut std::process::Child) {
    #[cfg(unix)]
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}
fn reader(mut source: impl Read, used: Arc<AtomicUsize>) -> WorkerResult<Vec<u8>> {
    let mut output = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = source
            .read(&mut chunk)
            .map_err(|_| WorkerError::PdfExportFailed)?;
        if n == 0 {
            break;
        }
        if used.fetch_add(n, Ordering::SeqCst).saturating_add(n) > 65536 {
            return Err(WorkerError::OutputLimitExceeded);
        }
        output.extend_from_slice(&chunk[..n]);
    }
    Ok(output)
}
fn configure_document_environment(command: &mut Command) {
    command
        .env_clear()
        .env("LANG", "C.UTF-8")
        .env("LC_ALL", "C.UTF-8")
        .env("HOME", "/tmp");
}
fn document_tool_command(tool: Tool, scratch: &Path, output: &Path) -> WorkerResult<Command> {
    let pdf = output.join("report.pdf");
    let executable = match tool {
        Tool::Compile => "typst",
        Tool::PdfInfo => "pdfinfo",
        Tool::PdfFonts => "pdffonts",
        Tool::PdfText => "pdftotext",
        Tool::Raster(_) => "pdftoppm",
    };
    let mut command = Command::new(format!("/opt/document/{executable}"));
    configure_document_environment(&mut command);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match tool {
        Tool::Compile => {
            command
                .args(["compile", "--root"])
                .arg(scratch)
                .args([
                    "--ignore-system-fonts",
                    "--font-path",
                    "/opt/document/fonts",
                    "--creation-timestamp",
                    "0",
                ])
                .arg(scratch.join("report.typ"))
                .arg(&pdf);
        }
        Tool::PdfInfo | Tool::PdfFonts => {
            command.arg(&pdf);
        }
        Tool::PdfText => {
            command.arg(&pdf).arg("-");
        }
        Tool::Raster(page) => {
            if !(1..=20).contains(&page) {
                return Err(WorkerError::InvalidInput);
            }
            command
                .args([
                    "-png",
                    "-singlefile",
                    "-scale-to",
                    "1600",
                    "-r",
                    "144",
                    "-f",
                ])
                .arg(page.to_string())
                .arg("-l")
                .arg(page.to_string())
                .arg(&pdf)
                .arg(output.join(format!("page-{page:03}")));
        }
    }
    Ok(command)
}

impl ToolRunner for ProcessRunner {
    fn run(&self, tool: Tool, scratch: &Path, output: &Path) -> WorkerResult<ToolOutput> {
        if Instant::now() >= self.deadline {
            return Err(WorkerError::OutputLimitExceeded);
        }
        let mut command = document_tool_command(tool, scratch, output)?;
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = command.spawn().map_err(|_| WorkerError::PdfExportFailed)?;
        let stdout = child.stdout.take().ok_or(WorkerError::PdfExportFailed)?;
        let stderr = child.stderr.take().ok_or(WorkerError::PdfExportFailed)?;
        let used = self.log_bytes.clone();
        let out = std::thread::spawn(move || reader(stdout, used));
        let used = self.log_bytes.clone();
        let err = std::thread::spawn(move || reader(stderr, used));
        let status = loop {
            if Instant::now() >= self.deadline || self.log_bytes.load(Ordering::SeqCst) > 65536 {
                terminate(&mut child);
                break Err(WorkerError::OutputLimitExceeded);
            }
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(_) => {
                    terminate(&mut child);
                    break Err(WorkerError::PdfExportFailed);
                }
            }
        };
        // End any descendants before joining pipe readers, including after an early parent exit.
        terminate(&mut child);
        let stdout = out.join().map_err(|_| WorkerError::PdfExportFailed)??;
        let stderr = err.join().map_err(|_| WorkerError::PdfExportFailed)??;
        if !status?.success() {
            return Err(if matches!(tool, Tool::Raster(_)) {
                WorkerError::PdfRenderFailed
            } else {
                WorkerError::PdfExportFailed
            });
        }
        Ok(ToolOutput { stdout, stderr })
    }
}
pub fn verify_assets(input: &DocumentEngineInput) -> WorkerResult<()> {
    for (path, expected) in [
        (
            PathBuf::from("/opt/document/fonts/NotoSansCJKsc-Regular.otf"),
            input.engine.font_regular_sha256.as_str(),
        ),
        (
            PathBuf::from("/opt/document/fonts/NotoSansCJKsc-Bold.otf"),
            input.engine.font_bold_sha256.as_str(),
        ),
        (
            std::env::current_exe().map_err(|_| WorkerError::PdfExportFailed)?,
            input.engine.worker_sha256.as_str(),
        ),
    ] {
        if document_sha256(&bytes(&path, 32 * 1024 * 1024)?) != expected {
            return Err(WorkerError::PdfExportFailed);
        }
    }
    if document_sha256(TEMPLATE.as_bytes()) != input.engine.template_sha256 {
        return Err(WorkerError::PdfExportFailed);
    }
    Ok(())
}

#[cfg(test)]
mod process_boundary_tests {
    use super::*;

    #[test]
    fn document_commands_are_closed_and_clear_inherited_environment() {
        let scratch = Path::new("scratch ; hostile");
        let output = Path::new("output ; hostile");
        for (tool, executable, expected) in [
            (
                Tool::Compile,
                "typst",
                vec![
                    "compile".into(),
                    "--root".into(),
                    scratch.as_os_str().to_owned(),
                    "--ignore-system-fonts".into(),
                    "--font-path".into(),
                    "/opt/document/fonts".into(),
                    "--creation-timestamp".into(),
                    "0".into(),
                    scratch.join("report.typ").into_os_string(),
                    output.join("report.pdf").into_os_string(),
                ],
            ),
            (
                Tool::PdfInfo,
                "pdfinfo",
                vec![output.join("report.pdf").into_os_string()],
            ),
            (
                Tool::PdfFonts,
                "pdffonts",
                vec![output.join("report.pdf").into_os_string()],
            ),
            (
                Tool::PdfText,
                "pdftotext",
                vec![output.join("report.pdf").into_os_string(), "-".into()],
            ),
            (
                Tool::Raster(20),
                "pdftoppm",
                vec![
                    "-png".into(),
                    "-singlefile".into(),
                    "-scale-to".into(),
                    "1600".into(),
                    "-r".into(),
                    "144".into(),
                    "-f".into(),
                    "20".into(),
                    "-l".into(),
                    "20".into(),
                    output.join("report.pdf").into_os_string(),
                    output.join("page-020").into_os_string(),
                ],
            ),
        ] {
            let command = document_tool_command(tool, scratch, output).unwrap();
            assert_eq!(
                command.get_program(),
                std::ffi::OsStr::new(&format!("/opt/document/{executable}"))
            );
            assert_eq!(
                command.get_args().map(|a| a.to_owned()).collect::<Vec<_>>(),
                expected
            );
            assert_eq!(
                command
                    .get_envs()
                    .map(|(k, v)| (
                        k.to_string_lossy().into_owned(),
                        v.unwrap().to_string_lossy().into_owned()
                    ))
                    .collect::<std::collections::BTreeMap<_, _>>(),
                [
                    ("HOME".into(), "/tmp".into()),
                    ("LANG".into(), "C.UTF-8".into()),
                    ("LC_ALL".into(), "C.UTF-8".into())
                ]
                .into_iter()
                .collect()
            );
        }
    }

    #[test]
    fn document_raster_rejects_invalid_pages_before_launch() {
        for page in [0, 21, u16::MAX] {
            assert!(matches!(
                document_tool_command(
                    Tool::Raster(page),
                    Path::new("scratch"),
                    Path::new("output")
                ),
                Err(WorkerError::InvalidInput)
            ));
        }
        assert!(
            document_tool_command(Tool::Raster(1), Path::new("scratch"), Path::new("output"))
                .is_ok()
        );
    }

    #[test]
    fn document_environment_drops_inherited_secrets_in_real_child() {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.env("ZEN_DOCUMENT_BOUNDARY_SECRET", "must-not-inherit");
        command.env("PATH", "untrusted-path");
        configure_document_environment(&mut command);
        let result = command
            .args([
                "--exact",
                "render::process_boundary_tests::document_environment_child_probe",
                "--nocapture",
            ])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{} stderr={}",
            String::from_utf8_lossy(&result.stdout), String::from_utf8_lossy(&result.stderr)
        );
        assert!(String::from_utf8_lossy(&result.stdout).contains("DOCUMENT_ENVIRONMENT_VERIFIED"));
    }

    #[test]
    fn document_environment_child_probe() {
        // The ordinary test harness has a host environment; the dedicated child does not.
        if std::env::var("LANG").as_deref() != Ok("C.UTF-8")
            || std::env::var("HOME").as_deref() != Ok("/tmp")
        {
            return;
        }
        assert!(std::env::var_os("ZEN_DOCUMENT_BOUNDARY_SECRET").is_none());
        assert!(std::env::var_os("PATH").is_none());
        assert_eq!(std::env::var("LC_ALL").unwrap(), "C.UTF-8");
        println!("DOCUMENT_ENVIRONMENT_VERIFIED");
    }
}
