//! Narrow component harnesses. These do not dispatch tools or replace runtime approval.
pub use crate::retrieval::budget::{
    WebConcurrency, WebConcurrencyLease, WebCreditBudget, WebCreditReservation, WebCreditUsage,
};
use std::sync::Arc;
use zen_agent_core::WebRetrievalProfileConfig;
use zen_agent_domain::RetrievalError;
use zen_agent_ports::{CredentialPoolPort, ToolExecutionContext};

pub async fn check_web_admission(
    profile: Option<WebRetrievalProfileConfig>,
    credentials: Arc<dyn CredentialPoolPort>,
    context: ToolExecutionContext,
    name: &str,
    json: &str,
) -> Result<(String, String, u32), RetrievalError> {
    let input = crate::retrieval::contract::parse_retrieval_input(name, json)?;
    crate::retrieval::admission::WebAdmission::new(profile, credentials)
        .check(&context, &input)
        .await
        .map(|v| v.evidence())
}
