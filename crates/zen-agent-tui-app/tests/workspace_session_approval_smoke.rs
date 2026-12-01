//! Phase 3 smoke: workspace-write approvals default to Session in the TUI reducer.

use zen_agent_client::ApprovalScopeSnapshot;
use zen_agent_presentation::{
    ApprovalBlock, BlockId, BlockMeta, CollapsePosture, PresentationField, Sensitivity,
};
use zen_agent_tui_app::app::{reduce, Action, AppState, ApprovalAction, SessionAction};
use zen_agent_tui_app::effect::{EffectCompletion, EffectKind, EffectResult, LoadedApproval};

const REQUEST_ID: &str = "workspace-write-approval-1";

fn meta(id: &str) -> BlockMeta {
    BlockMeta {
        id: BlockId(id.to_owned()),
        revision: 1,
        stream_key: None,
        sequence_no: Some(1),
        occurred_at: None,
        sensitivity: Sensitivity::OperatorSafe,
        collapse: CollapsePosture::Expanded,
    }
}

fn safe_approval() -> ApprovalBlock {
    ApprovalBlock {
        meta: meta("approval"),
        request_digest: "safe-digest".to_owned(),
        state: "PENDING".to_owned(),
        summary: "action=native.fs.write".to_owned(),
        reason_code: Some("workspace write".to_owned()),
        fields: vec![PresentationField {
            key: "action",
            value: "native.fs.write".to_owned(),
        }],
    }
}

#[test]
fn workspace_write_approval_defaults_to_session_and_submits_session() {
    let mut state = AppState::default();
    let load = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".into())),
    )
    .effects
    .into_iter()
    .find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. }))
    .unwrap();
    let mut block = safe_approval();
    block.fields = [
        ("action", "native.fs.write"),
        ("requested_scope", "session"),
        ("path", "note.txt"),
    ]
    .into_iter()
    .map(|(key, value)| PresentationField {
        key,
        value: value.into(),
    })
    .collect();
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".into(),
                blocks: vec![],
                applied_sequence: 0,
                pending_approval: Some(LoadedApproval {
                    approval_request_id: REQUEST_ID.into(),
                    block,
                    legal_scopes: vec![ApprovalScopeSnapshot::Once, ApprovalScopeSnapshot::Session],
                    reusable_approval_allowed: true,
                }),
            },
        }),
    );
    assert_eq!(
        state.approval.as_ref().unwrap().selected_scope,
        ApprovalScopeSnapshot::Session
    );
    let submitted = reduce(&mut state, Action::Approval(ApprovalAction::Submit));
    assert!(matches!(
        submitted.effects[0].kind,
        EffectKind::RespondApproval {
            approval_scope: ApprovalScopeSnapshot::Session,
            ..
        }
    ));
}
