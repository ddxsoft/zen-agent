use zen_agent_domain::document_delivery::DocumentEngineInput;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerError {
    InvalidInput,
    PdfExportFailed,
    PdfRenderFailed,
    OutputLimitExceeded,
}
pub type WorkerResult<T> = Result<T, WorkerError>;
impl WorkerError {
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidInput => "invalid_input",
            Self::PdfExportFailed => "pdf_export_failed",
            Self::PdfRenderFailed => "pdf_render_failed",
            Self::OutputLimitExceeded => "output_limit_exceeded",
        }
    }
}
pub fn read_input(raw: &[u8]) -> WorkerResult<DocumentEngineInput> {
    if raw.len() > 65536 {
        return Err(WorkerError::InvalidInput);
    }
    let text = std::str::from_utf8(raw).map_err(|_| WorkerError::InvalidInput)?;
    let value = zen_agent_domain::mobile_access::parse_json_strict(text)
        .map_err(|_| WorkerError::InvalidInput)?;
    let input: DocumentEngineInput =
        serde_json::from_value(value).map_err(|_| WorkerError::InvalidInput)?;
    input.validate().map_err(|_| WorkerError::InvalidInput)?;
    Ok(input)
}
