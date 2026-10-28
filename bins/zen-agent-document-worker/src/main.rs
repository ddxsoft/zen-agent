use std::{io::Read, path::Path};
use zen_agent_document_worker::{
    contract::{read_input, WorkerError, WorkerResult},
    render::{render, verify_assets, ProcessRunner},
};
fn execute() -> WorkerResult<()> {
    let runner = ProcessRunner::default();
    if std::env::args_os().len() != 1 {
        return Err(WorkerError::InvalidInput);
    }
    let mut raw = Vec::new();
    std::fs::File::open("/input/report.json")
        .map_err(|_| WorkerError::InvalidInput)?
        .take(65537)
        .read_to_end(&mut raw)
        .map_err(|_| WorkerError::InvalidInput)?;
    let input = read_input(&raw)?;
    verify_assets(&input)?;
    let scratch = Path::new("/tmp/document");
    std::fs::create_dir(scratch).map_err(|_| WorkerError::PdfExportFailed)?;
    match render(&input, scratch, Path::new("/output"), &runner) {
        Ok(_) => Ok(()),
        Err(error) => {
            // A handled stage failure is a sealed protocol result, never a Ready document.
            if Path::new("/output/manifest.json").is_file() {
                eprintln!("{}", error.code());
                Ok(())
            } else {
                Err(error)
            }
        }
    }
}
fn main() {
    if let Err(error) = execute() {
        eprintln!("{}", error.code());
        std::process::exit(1);
    }
}
