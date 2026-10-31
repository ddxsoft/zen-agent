//! Fixed-origin local control-plane entries; transport provenance is never a request field.
use std::net::SocketAddr;
use tonic::{Request, Response, Status};
use zen_agent_proto::control as wire;

fn local_ingress<T>(
    listener: SocketAddr,
    request: &Request<T>,
) -> Result<zen_agent_app::TrustedIngressContext, Status> {
    let peer = request
        .extensions()
        .get::<tonic::transport::server::TcpConnectInfo>()
        .and_then(|info| info.remote_addr);
    zen_agent_app::TrustedIngressContext::local_loopback_control_plane(listener, peer)
        .map_err(|_| Status::permission_denied("knowledge.feedback_local_provenance_required"))
}
fn error(e: anyhow::Error) -> Status {
    let text = e.to_string();
    match text.as_str() {
        "knowledge.feedback_disabled" => Status::failed_precondition(text),
        "knowledge.feedback_local_provenance_required" | "knowledge.feedback_scope_denied" => {
            Status::permission_denied(text)
        }
        "knowledge.feedback_search_unavailable" | "knowledge.feedback_source_unavailable" => {
            Status::not_found(text)
        }
        "knowledge.feedback_event_conflict" | "knowledge.feedback_request_conflict" => {
            Status::already_exists(text)
        }
        "knowledge.feedback_capacity_exceeded" => Status::resource_exhausted(text),
        _ if text.starts_with("knowledge.feedback_invalid_")
            || text == "knowledge.feedback_version_required" =>
        {
            Status::invalid_argument("knowledge.feedback_invalid_input")
        }
        _ => Status::unavailable("knowledge.feedback_store_unavailable"),
    }
}
pub(crate) async fn record(
    app: &zen_agent_app::ZenAgentApp,
    listener: SocketAddr,
    request: Request<wire::RecordKnowledgeFeedbackRequest>,
) -> Result<Response<wire::RecordKnowledgeFeedbackReply>, Status> {
    let ingress = local_ingress(listener, &request)?;
    let request = request.into_inner();
    let label = match request.label.as_str() {
        "useful" => zen_agent_domain::KnowledgeFeedbackLabel::Useful,
        "not-useful" => zen_agent_domain::KnowledgeFeedbackLabel::NotUseful,
        "incorrect" => zen_agent_domain::KnowledgeFeedbackLabel::Incorrect,
        "outdated" => zen_agent_domain::KnowledgeFeedbackLabel::Outdated,
        _ => return Err(Status::invalid_argument("knowledge.feedback_invalid_input")),
    };
    let input = zen_agent_domain::KnowledgeFeedbackInput {
        request_id: request.request_id,
        search_id: request.search_id,
        source_id: request.source_id,
        content_version: request.content_version,
        label,
    };
    let receipt = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        app.record_user_knowledge_feedback(request.session_id, input, ingress),
    )
    .await
    .map_err(|_| Status::deadline_exceeded("knowledge.feedback_timeout"))?
    .map_err(error)?;
    Ok(Response::new(wire::RecordKnowledgeFeedbackReply {
        receipt: Some(wire::KnowledgeFeedbackReceiptSnapshot {
            feedback_id: receipt.feedback_id,
            stored: receipt.stored,
        }),
    }))
}
pub(crate) async fn usage(
    app: &zen_agent_app::ZenAgentApp,
    listener: SocketAddr,
    request: Request<wire::GetKnowledgeUsageRequest>,
) -> Result<Response<wire::GetKnowledgeUsageReply>, Status> {
    let ingress = local_ingress(listener, &request)?;
    let request = request.into_inner();
    let days = if request.days == 0 { 7 } else { request.days };
    if !(1..=30).contains(&days) {
        return Err(Status::invalid_argument("knowledge.feedback_invalid_days"));
    }
    let report = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        app.knowledge_usage_for_operator(request.session_id, days as u8, ingress),
    )
    .await
    .map_err(|_| Status::deadline_exceeded("knowledge.feedback_timeout"))?
    .map_err(error)?;
    Ok(Response::new(wire::GetKnowledgeUsageReply {
        report: Some(map_report(report)?),
    }))
}
fn map_report(
    r: zen_agent_domain::KnowledgeUsageReport,
) -> Result<wire::KnowledgeUsageReportSnapshot, Status> {
    Ok(wire::KnowledgeUsageReportSnapshot {
        days: u32::from(r.days),
        window_start: r
            .window_start
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|_| Status::internal("knowledge.feedback_invalid_report"))?,
        window_end: r
            .window_end
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|_| Status::internal("knowledge.feedback_invalid_report"))?,
        searches: r.searches,
        no_results: r.no_results,
        search_failed: r.search_failed,
        fetched: r.fetched,
        fetch_failed: r.fetch_failed,
        consumed: r.consumed,
        cited: r.cited,
        user_useful: r.user_useful,
        user_not_useful: r.user_not_useful,
        user_incorrect: r.user_incorrect,
        user_outdated: r.user_outdated,
        agent_observations: r.agent_observations,
        dropped_count: r.dropped_count,
        dropped_count_complete: r.dropped_count_complete,
        sample_count: r.sample_count,
        sources: r
            .sources
            .into_iter()
            .map(|s| wire::KnowledgeSourceUsageSnapshot {
                source_id: s.source_id,
                content_version: s.content_version,
                fetched: s.fetched,
                consumed: s.consumed,
                cited: s.cited,
                user_incorrect: s.user_incorrect,
                user_outdated: s.user_outdated,
                agent_observations: s.agent_observations,
                sample_count: s.sample_count,
            })
            .collect(),
        sources_truncated: r.sources_truncated,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_feedback_requires_both_actual_loopback_listener_and_observed_peer() {
        let local = "127.0.0.1:1234".parse().unwrap();
        assert!(local_ingress(local, &Request::new(())).is_err());
        let mut request = Request::new(());
        request
            .extensions_mut()
            .insert(tonic::transport::server::TcpConnectInfo {
                local_addr: Some(local),
                remote_addr: Some("192.0.2.1:9000".parse().unwrap()),
            });
        assert!(local_ingress(local, &request).is_err());
        request
            .extensions_mut()
            .insert(tonic::transport::server::TcpConnectInfo {
                local_addr: Some(local),
                remote_addr: Some("127.0.0.1:9000".parse().unwrap()),
            });
        assert!(local_ingress("0.0.0.0:1234".parse().unwrap(), &request).is_err());
        assert!(local_ingress(local, &request).is_ok());
    }
}
