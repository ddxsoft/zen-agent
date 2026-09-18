use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, Result};

const SCHEMA_REVISION: &str = "v0.20.0-m6-approval-count-v1";
const STEP_IDS: [&str; 4] = ["P1", "W1", "P2", "W2"];
const STEP_FAMILIES: [&str; 4] = [
    "constrained_snapshot_test",
    "brokered_workspace_write",
    "constrained_snapshot_test",
    "brokered_workspace_write",
];
const EXPECTED_COUNTS: [u32; 4] = [1, 1, 0, 0];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalCountCorpus {
    pub schema_revision: String,
    pub corpus_id: String,
    pub workspace_id: String,
    pub session_id: String,
    pub steps: Vec<ApprovalCountStep>,
    pub negative_variants: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalCountStep {
    pub id: String,
    pub family: String,
    pub expected_new_approvals: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalCountObservation {
    pub step_id: String,
    pub workspace_id: String,
    pub session_id: String,
    pub family: String,
    pub request_id: String,
    pub audit_id: String,
}

pub fn parse_approval_count_corpus(value: &str) -> Result<ApprovalCountCorpus> {
    let value: serde_json::Value = serde_json::from_str(value)?;
    let object = exact_object(
        &value,
        &[
            "schema_revision",
            "corpus_id",
            "workspace_id",
            "session_id",
            "steps",
            "negative_variants",
        ],
    )?;
    let steps = object
        .get("steps")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("approval count steps must be an array"))?
        .iter()
        .map(|value| {
            let step = exact_object(value, &["id", "family", "expected_new_approvals"])?;
            Ok(ApprovalCountStep {
                id: required_string(step, "id")?,
                family: required_string(step, "family")?,
                expected_new_approvals: u32::try_from(
                    step.get("expected_new_approvals")
                        .and_then(serde_json::Value::as_u64)
                        .ok_or_else(|| anyhow::anyhow!("invalid expected approval count"))?,
                )?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let negative_variants = object
        .get("negative_variants")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("negative variants must be an array"))?
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| anyhow::anyhow!("negative variant must be a string"))
        })
        .collect::<Result<Vec<_>>>()?;
    let corpus = ApprovalCountCorpus {
        schema_revision: required_string(object, "schema_revision")?,
        corpus_id: required_string(object, "corpus_id")?,
        workspace_id: required_string(object, "workspace_id")?,
        session_id: required_string(object, "session_id")?,
        steps,
        negative_variants,
    };
    if corpus.schema_revision != SCHEMA_REVISION
        || corpus.corpus_id != "m6-minimal-scoped-approval"
        || corpus.workspace_id.trim().is_empty()
        || corpus.session_id.trim().is_empty()
        || corpus.steps.len() != STEP_IDS.len()
    {
        bail!("invalid M6 approval count corpus identity");
    }
    for (index, step) in corpus.steps.iter().enumerate() {
        if step.id != STEP_IDS[index]
            || step.family != STEP_FAMILIES[index]
            || step.expected_new_approvals != EXPECTED_COUNTS[index]
        {
            bail!("invalid M6 approval count corpus step");
        }
    }
    let negatives = corpus
        .negative_variants
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    if negatives.len() != corpus.negative_variants.len()
        || negatives
            != BTreeSet::from([
                "cross_session_reuse",
                "cross_workspace_reuse",
                "high_risk_reuse",
                "merged_process_and_write_grant",
                "opaque_rw_process_reuse",
                "zero_first_approval",
            ])
    {
        bail!("invalid M6 approval count negative variants");
    }
    Ok(corpus)
}

fn exact_object<'a>(
    value: &'a serde_json::Value,
    expected: &[&str],
) -> Result<&'a serde_json::Map<String, serde_json::Value>> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("approval count value must be an object"))?;
    let keys = object.keys().map(String::as_str).collect::<BTreeSet<_>>();
    if keys != expected.iter().copied().collect::<BTreeSet<_>>() {
        bail!("approval count object has an invalid field set");
    }
    Ok(object)
}

fn required_string(
    object: &serde_json::Map<String, serde_json::Value>,
    field: &str,
) -> Result<String> {
    object
        .get(field)
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("approval count field {field} must be a non-empty string"))
}

pub fn count_scoped_approval_observations(
    corpus: &ApprovalCountCorpus,
    observations: &[ApprovalCountObservation],
) -> Result<BTreeMap<String, u32>> {
    let mut identities = BTreeSet::new();
    let mut request_audits = BTreeMap::<String, String>::new();
    let mut audit_requests = BTreeMap::<String, String>::new();
    let mut counts = corpus
        .steps
        .iter()
        .map(|step| (step.id.clone(), 0_u32))
        .collect::<BTreeMap<_, _>>();
    for observation in observations {
        if observation.request_id.trim().is_empty() || observation.audit_id.trim().is_empty() {
            bail!("approval count observation identity is incomplete");
        }
        let Some(step) = corpus
            .steps
            .iter()
            .find(|step| step.id == observation.step_id)
        else {
            continue;
        };
        if observation.workspace_id != corpus.workspace_id
            || observation.session_id != corpus.session_id
            || observation.family != step.family
        {
            continue;
        }
        if request_audits
            .insert(observation.request_id.clone(), observation.audit_id.clone())
            .is_some_and(|previous| previous != observation.audit_id)
            || audit_requests
                .insert(observation.audit_id.clone(), observation.request_id.clone())
                .is_some_and(|previous| previous != observation.request_id)
        {
            bail!("approval count observation identity conflicts");
        }
        if identities.insert((observation.request_id.clone(), observation.audit_id.clone())) {
            *counts
                .get_mut(&observation.step_id)
                .expect("corpus step initialized") += 1;
        }
    }
    Ok(counts)
}
