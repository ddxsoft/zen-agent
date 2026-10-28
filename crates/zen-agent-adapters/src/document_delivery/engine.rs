use async_trait::async_trait;
use std::sync::Arc;
use zen_agent_domain::{document_delivery::*, mobile_access::*};
use zen_agent_ports::document_delivery::*;
pub struct DocumentEngineAdapter {
    execution: Arc<dyn DocumentExecutionPort>,
    reader: Arc<dyn DocumentBundleReadPort>,
}
impl DocumentEngineAdapter {
    pub fn new(
        execution: Arc<dyn DocumentExecutionPort>,
        reader: Arc<dyn DocumentBundleReadPort>,
    ) -> Self {
        Self { execution, reader }
    }
}
#[async_trait]
impl DocumentEnginePort for DocumentEngineAdapter {
    async fn cancel_pending(&self, input: &DocumentEngineInput) -> AccessResult<()> {
        self.execution.cancel_pending(input).await
    }
    fn identity(&self) -> AccessResult<DocumentEngineIdentity> {
        let identity = self
            .execution
            .identity()
            .map_err(|_| AccessError::new("setup_needed", 503, false))?;
        identity
            .validate()
            .map_err(|_| AccessError::new("setup_needed", 503, false))?;
        Ok(identity)
    }
    async fn execute(
        &self,
        input: DocumentEngineInput,
        cancellation: tokio_util::sync::CancellationToken,
    ) -> AccessResult<DocumentEngineOutcome> {
        input.validate()?;
        if self.identity()? != input.engine {
            return Err(AccessError::new("setup_needed", 503, false));
        }
        if cancellation.is_cancelled() {
            return Ok(stopped(
                false,
                true,
                DocumentStageStatus::Pending,
                DocumentStageStatus::Pending,
                "export_cancelled",
            ));
        }
        let candidate = match self
            .execution
            .execute(input.clone(), cancellation.clone())
            .await
        {
            Ok(DocumentExecutionOutcome::AwaitingApproval(approval)) => {
                return Ok(DocumentEngineOutcome::AwaitingApproval(approval))
            }
            Ok(DocumentExecutionOutcome::Stopped {
                execution_blocked,
                cancelled,
                error_code,
            }) => {
                return Ok(stopped(
                    execution_blocked,
                    cancelled,
                    DocumentStageStatus::Failed,
                    DocumentStageStatus::Pending,
                    safe_code(&error_code),
                ))
            }
            Ok(DocumentExecutionOutcome::Candidate(candidate)) => candidate,
            Err(_) => {
                return Ok(stopped(
                    true,
                    cancellation.is_cancelled(),
                    DocumentStageStatus::Interrupted,
                    DocumentStageStatus::Pending,
                    "document_execution_uncertain",
                ))
            }
        };
        let result = self.reader.read_sealed_result(&candidate, &input).await;
        let (export_status, render_status) = match &result {
            Ok(DocumentSealedOutcome::Completed(_)) => (
                DocumentStageStatus::Succeeded,
                DocumentStageStatus::Succeeded,
            ),
            Ok(DocumentSealedOutcome::Failed {
                export_status,
                render_status,
                ..
            }) => (*export_status, *render_status),
            Err(_) => (DocumentStageStatus::Failed, DocumentStageStatus::Pending),
        };
        // The validated bytes are owned before the sealed candidate is removed.
        // An unproven discard must retain the recovery block and worker slot.
        if self.execution.discard(&candidate).await.is_err() {
            return Ok(stopped(
                true,
                false,
                export_status,
                render_status,
                "document_cleanup_uncertain",
            ));
        }
        if cancellation.is_cancelled() {
            return Ok(stopped(
                false,
                true,
                export_status,
                render_status,
                "export_cancelled",
            ));
        }
        match result {
            Ok(DocumentSealedOutcome::Completed(bundle)) => {
                bundle.validate(&input)?;
                Ok(DocumentEngineOutcome::Completed(bundle))
            }
            Ok(DocumentSealedOutcome::Failed { error_code, .. }) => Ok(stopped(
                false,
                false,
                export_status,
                render_status,
                safe_code(&error_code),
            )),
            Err(_) => Ok(stopped(
                false,
                false,
                export_status,
                render_status,
                "invalid_document_bundle",
            )),
        }
    }
}

fn stopped(
    blocked: bool,
    cancelled: bool,
    export_status: DocumentStageStatus,
    render_status: DocumentStageStatus,
    code: &str,
) -> DocumentEngineOutcome {
    DocumentEngineOutcome::Stopped {
        phase: if blocked {
            DocumentExportPhase::Interrupted
        } else if cancelled {
            DocumentExportPhase::Cancelled
        } else {
            DocumentExportPhase::Failed
        },
        execution_blocked: blocked,
        export_status,
        render_status,
        error_code: code.into(),
    }
}
fn safe_code(code: &str) -> &str {
    match code {
        "pdf_export_failed"
        | "pdf_render_failed"
        | "output_limit_exceeded"
        | "invalid_document_bundle"
        | "approval_denied"
        | "approval_expired"
        | "setup_needed"
        | "export_cancelled" => code,
        _ => "document_execution_failed",
    }
}
