use anyhow::Result;
use zen_agent_app::{
    AttachSessionSkillDirectRequest, GetSessionSkillStateRequest, PreviewSkillForSessionRequest,
    RuntimeTestBuilder, SessionSkillOperatorSource,
};

#[tokio::test]
async fn all_session_skill_rollback_flag_combinations_preserve_boundaries() -> Result<()> {
    for discovery in [false, true] {
        for proposals in [false, true] {
            for inheritance in [false, true] {
                let app = RuntimeTestBuilder::sqlite()
                    .with_session_skill_rollback_flags(discovery, proposals, inheritance)
                    .build_memory_aware()
                    .await?;
                let session = app.session().start_session().await?;
                let preview = app
                    .preview_skill_for_session_for_test(PreviewSkillForSessionRequest {
                        session_id: session.session_id.clone(),
                        skill_name: "skill.safe-execution".to_owned(),
                        intent_summary: None,
                    })
                    .await?;
                assert_eq!(preview.proposal().is_some(), proposals);
                let untouched = app
                    .get_session_skill_state_for_test(GetSessionSkillStateRequest {
                        session_id: session.session_id.clone(),
                    })
                    .await?;
                assert!(
                    untouched.active().is_empty(),
                    "preview must never auto attach"
                );

                let diagnostics = app.diagnostics().inspect_tool_diagnostics().await?;
                for name in ["skill.recommend", "skill.preview"] {
                    assert_eq!(
                        diagnostics.tools.iter().find(|tool| tool.name == name).is_some_and(|tool| tool.model_visible),
                        discovery,
                        "visibility mismatch for {name}: d={discovery} p={proposals} i={inheritance}",
                    );
                }

                app.attach_session_skill_direct_for_test(AttachSessionSkillDirectRequest {
                    session_id: session.session_id.clone(),
                    skill_name: "skill.safe-execution".to_owned(),
                    expected_revision: 0,
                    operator_source: SessionSkillOperatorSource::Api,
                })
                .await?;
                app.session()
                    .submit_prompt(session.session_id.clone(), "confirmed".to_owned())
                    .await?;
                let confirmed_request = app
                    .captured_requests_for_test()
                    .last()
                    .cloned()
                    .expect("confirmed request");
                assert_eq!(
                    confirmed_request
                        .messages
                        .iter()
                        .any(|message| message.content.contains("Loaded skill blocks:")
                            && message.content.contains("skill.safe-execution")),
                    inheritance,
                );
                let persisted = app
                    .get_session_skill_state_for_test(GetSessionSkillStateRequest {
                        session_id: session.session_id,
                    })
                    .await?;
                assert_eq!(
                    persisted.active().len(),
                    1,
                    "rollback must not delete persisted state"
                );

                let legacy = app.session().start_session().await?;
                app.session()
                    .submit_prompt_with_skills(
                        legacy.session_id,
                        "legacy".to_owned(),
                        vec!["skill.safe-execution".to_owned()],
                    )
                    .await?;
                let legacy_request = app
                    .captured_requests_for_test()
                    .last()
                    .cloned()
                    .expect("legacy request");
                assert!(legacy_request
                    .messages
                    .iter()
                    .any(|message| message.content.contains("Loaded skill blocks:")
                        && message.content.contains("skill.safe-execution")));
            }
        }
    }
    Ok(())
}
