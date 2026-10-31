#[path = "knowledge_feedback.rs"]
mod feedback;
pub use feedback::*;
use std::collections::BTreeMap;

use zen_agent_proto::control::{
    knowledge_control_client::KnowledgeControlClient, CheckKnowledgeBackendRequest,
    InspectKnowledgeBackendRequest, ListKnowledgeBackendsRequest, SearchKnowledgeRequest,
};

use crate::{
    mapping::{
        map_knowledge_backend_snapshot, map_knowledge_check_snapshot, map_knowledge_list_snapshot,
        map_knowledge_search_snapshot,
    },
    ClientError, KnowledgeBackendSnapshot, KnowledgeCheckSnapshot, KnowledgeListSnapshot,
    KnowledgeSearchSnapshot,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeSearchCommand {
    pub query_text: String,
    pub backend_ids: Vec<String>,
    pub source_ids: Vec<String>,
    pub metadata_filter: BTreeMap<String, String>,
    pub top_k: u32,
    pub token_budget: u32,
    pub timeout_ms: u64,
}

pub async fn list_knowledge_backends(
    endpoint: String,
) -> Result<KnowledgeListSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(&endpoint).await?;
    let mut client = KnowledgeControlClient::new(channel);
    let reply = client
        .list_knowledge_backends(ListKnowledgeBackendsRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    map_knowledge_list_snapshot(reply)
}

pub async fn inspect_knowledge_backend(
    endpoint: String,
    backend_id: String,
) -> Result<KnowledgeBackendSnapshot, ClientError> {
    require_non_empty("backend_id", &backend_id)?;
    let channel = crate::connect::connect_channel(&endpoint).await?;
    let mut client = KnowledgeControlClient::new(channel);
    let backend = client
        .inspect_knowledge_backend(InspectKnowledgeBackendRequest { backend_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner()
        .backend
        .ok_or_else(|| invalid_response("missing inspected knowledge backend"))?;
    map_knowledge_backend_snapshot(backend)
}

pub async fn check_knowledge_backend(
    endpoint: String,
    backend_id: String,
) -> Result<KnowledgeCheckSnapshot, ClientError> {
    require_non_empty("backend_id", &backend_id)?;
    let channel = crate::connect::connect_channel(&endpoint).await?;
    let mut client = KnowledgeControlClient::new(channel);
    let evidence = client
        .check_knowledge_backend(CheckKnowledgeBackendRequest { backend_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner()
        .evidence
        .ok_or_else(|| invalid_response("missing knowledge check evidence"))?;
    map_knowledge_check_snapshot(evidence)
}

pub async fn search_knowledge(
    endpoint: String,
    request: KnowledgeSearchCommand,
) -> Result<KnowledgeSearchSnapshot, ClientError> {
    require_non_empty("query_text", &request.query_text)?;
    let channel = crate::connect::connect_channel(&endpoint).await?;
    let mut client = KnowledgeControlClient::new(channel);
    let reply = client
        .search_knowledge(SearchKnowledgeRequest {
            query_text: request.query_text,
            backend_ids: request.backend_ids,
            source_ids: request.source_ids,
            metadata_filter: request.metadata_filter.into_iter().collect(),
            top_k: request.top_k,
            token_budget: request.token_budget,
            timeout_ms: request.timeout_ms,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    map_knowledge_search_snapshot(reply)
}

fn require_non_empty(field: &str, value: &str) -> Result<(), ClientError> {
    if value.trim().is_empty() {
        return Err(ClientError::RpcFailed {
            code: "INVALID_ARGUMENT".to_owned(),
            message: format!("{field} is required"),
        });
    }
    Ok(())
}

fn invalid_response(message: &str) -> ClientError {
    ClientError::InvalidResponse {
        message: message.to_owned(),
    }
}
