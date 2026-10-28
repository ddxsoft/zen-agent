//! Projection accepts stored output facts, never a client supplied report.
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    document_delivery::{ReportProjectionIdentity, ValidatedReport},
    mobile_access::*,
};

pub const REPORT_SCHEMA_JSON: &str =
    include_str!("../../../../examples/document-delivery/report.schema.json");

pub fn report_projection_identity() -> ReportProjectionIdentity {
    ReportProjectionIdentity {
        revision: "zen-report-v1".into(),
        report_pointer: "/draft".into(),
        schema_sha256: format!("{:x}", Sha256::digest(REPORT_SCHEMA_JSON.as_bytes())),
    }
}

pub fn project_report(output: &OutputRecord) -> AccessResult<ValidatedReport> {
    ValidatedReport::from_ready_output(output, &report_projection_identity())
}
