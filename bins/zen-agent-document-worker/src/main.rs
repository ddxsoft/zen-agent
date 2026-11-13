use std::{io::Read, path::Path};
use zen_agent_document_worker::{
    contract::{read_input, WorkerError, WorkerResult},
    render::{render, verify_assets, ProcessRunner},
};
fn execute() -> WorkerResult<()> {
    let runner = ProcessRunner::default();
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (input_path, output_path, scratch_path) = if args.is_empty() {
        (
            std::path::PathBuf::from("/input/report.json"),
            std::path::PathBuf::from("/output"),
            std::path::PathBuf::from("/tmp/document"),
        )
    } else if args.len() == 3 && args[0] == "--session" {
        let relative = |raw: &str| {
            !raw.is_empty()
                && std::path::Path::new(raw)
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
        };
        if !relative(&args[1]) || !relative(&args[2]) {
            return Err(WorkerError::InvalidInput);
        }
        let input = Path::new("/workspace")
            .join(&args[1])
            .canonicalize()
            .map_err(|_| WorkerError::InvalidInput)?;
        let output = Path::new("/workspace").join(&args[2]);
        let parent = output
            .parent()
            .ok_or(WorkerError::InvalidInput)?
            .canonicalize()
            .map_err(|_| WorkerError::InvalidInput)?;
        if !input.starts_with("/workspace/files") || !parent.starts_with("/workspace/outputs") {
            return Err(WorkerError::InvalidInput);
        }
        let output = parent.join(output.file_name().ok_or(WorkerError::InvalidInput)?);
        std::fs::create_dir(&output).map_err(|_| WorkerError::InvalidInput)?;
        (
            input,
            output,
            std::path::PathBuf::from(format!("/tmp/document-{}", std::process::id())),
        )
    } else {
        return Err(WorkerError::InvalidInput);
    };
    let mut raw = Vec::new();
    std::fs::File::open(input_path)
        .map_err(|_| WorkerError::InvalidInput)?
        .take(65537)
        .read_to_end(&mut raw)
        .map_err(|_| WorkerError::InvalidInput)?;
    let input = read_input(&raw)?;
    verify_assets(&input)?;
    let scratch = scratch_path.as_path();
    std::fs::create_dir(scratch).map_err(|_| WorkerError::PdfExportFailed)?;
    let result = match render(&input, scratch, &output_path, &runner) {
        Ok(_) => Ok(()),
        Err(error) => {
            // A handled stage failure is a sealed protocol result, never a Ready document.
            if output_path.join("manifest.json").is_file() {
                eprintln!("{}", error.code());
                Ok(())
            } else {
                Err(error)
            }
        }
    };
    if !args.is_empty() {
        let _ = std::fs::remove_dir_all(scratch);
    }
    result
}
fn main() {
    if let Err(error) = execute() {
        eprintln!("{}", error.code());
        std::process::exit(1);
    }
}
