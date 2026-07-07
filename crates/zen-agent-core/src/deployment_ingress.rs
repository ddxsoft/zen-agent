use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicIngressExposure {
    pub process: String,
    pub adapter_id: String,
    pub route_kind: String,
    pub public_enabled: bool,
    pub public_url_summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DualIngressWarning {
    pub reason_code: String,
    pub adapter_id: String,
    pub public_route_count: usize,
    pub process_summaries: Vec<String>,
    pub route_kinds: Vec<String>,
}

pub fn validate_single_public_ingress_per_adapter(
    exposures: &[PublicIngressExposure],
) -> Vec<DualIngressWarning> {
    let mut by_adapter: BTreeMap<&str, Vec<&PublicIngressExposure>> = BTreeMap::new();
    for exposure in exposures.iter().filter(|exposure| exposure.public_enabled) {
        if !exposure.adapter_id.trim().is_empty() {
            by_adapter
                .entry(exposure.adapter_id.as_str())
                .or_default()
                .push(exposure);
        }
    }

    by_adapter
        .into_iter()
        .filter_map(|(adapter_id, routes)| {
            if routes.len() <= 1 {
                return None;
            }
            Some(DualIngressWarning {
                reason_code: "DUAL_INGRESS_WARNING".to_owned(),
                adapter_id: adapter_id.to_owned(),
                public_route_count: routes.len(),
                process_summaries: routes.iter().map(|route| route.process.clone()).collect(),
                route_kinds: routes
                    .iter()
                    .map(|route| route.route_kind.clone())
                    .collect(),
            })
        })
        .collect()
}
