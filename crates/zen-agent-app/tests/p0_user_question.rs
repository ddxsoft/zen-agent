use anyhow::Result;
use serde_json::json;
use zen_agent_domain::{InteractionDecision, InteractionState, UserQuestion};

#[test]
fn question_decisions_require_an_authorized_option_or_text() -> Result<()> {
    let mut question: UserQuestion = serde_json::from_value(json!({
        "question": "Which format?",
        "options": [{ "id": "markdown", "label": "Markdown" }]
    }))?;
    question.validate()?;
    assert_eq!(
        InteractionDecision::ChooseOption {
            option_id: "markdown".into()
        }
        .for_question(&question)?,
        (
            InteractionState::Resolved,
            json!({"status": "answered", "option_id": "markdown"})
        ),
    );
    assert!(InteractionDecision::ChooseOption {
        option_id: "pdf".into()
    }
    .for_question(&question)
    .is_err());
    let text = InteractionDecision::AnswerText { text: "PDF".into() };
    assert!(text.for_question(&question).is_err());
    question.allow_free_text = Some(true);
    assert_eq!(
        text.for_question(&question)?.1,
        json!({"status": "answered", "text": "PDF"})
    );
    question.options.clear();
    question.allow_free_text = Some(false);
    assert_eq!(text.for_question(&question)?.0, InteractionState::Resolved);
    assert_eq!(
        InteractionDecision::CancelInteraction.for_question(&question)?,
        (InteractionState::Cancelled, json!({"status": "cancelled"}))
    );
    Ok(())
}

#[test]
fn question_and_answer_limits_count_utf8_bytes() -> Result<()> {
    let question: UserQuestion = serde_json::from_value(json!({ "question": "问".repeat(342) }))?;
    assert!(question.validate().is_err());
    let question: UserQuestion = serde_json::from_value(json!({ "question": "问".repeat(341) }))?;
    assert!(question.validate().is_ok());
    let text = InteractionDecision::AnswerText {
        text: "答".repeat(1366),
    };
    assert!(text.for_question(&question).is_err());
    Ok(())
}
