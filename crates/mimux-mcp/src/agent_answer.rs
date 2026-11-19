//! Answers a waiting Claude Code agent through the dialog keys mimux-server types into its pane.

use mimux_client::host_request;
use mimux_models::{
    RemoteHost,
    agents::{
        AgentActivityRevision, AgentAnswer, AgentConversationId, AgentFreeAnswer, AgentHarness,
        AgentQuestionAnswer, AgentQuestionAnswers, AgentStatus, AgentsSnapshot,
        RemoteHostAgentsObservation,
    },
};
use mimux_wire::{agents::AgentAnswerRequest, pb};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{ToolError, connection::Server, vocabulary};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Parameters {
    /// The conversation ID `agent_find` lists.
    conversation: String,
    /// The revision `agent_find` listed with the prompt.
    revision: u64,
    answer: AnswerKind,
    /// For answer=option: the 0-based option of its only question.
    option: Option<u8>,
    /// For answer=questions: one answer per question, in order.
    questions: Option<Vec<QuestionAnswer>>,
}

/// allow or deny a permission; option or questions answer questions; retry a failed turn.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum AnswerKind {
    Allow,
    Deny,
    Option,
    Questions,
    Retry,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct QuestionAnswer {
    /// The 0-based options chosen.
    #[serde(default)]
    options: Vec<u8>,
    /// Your own answer, on one line.
    text: Option<String>,
}

pub(crate) async fn execute(server: &Server, parameters: Parameters) -> Result<String, ToolError> {
    let conversation = AgentConversationId::try_new(parameters.conversation.clone())
        .map_err(|error| ToolError::InvalidInput(error.to_string()))?;
    let revision = AgentActivityRevision::new(parameters.revision);
    let answer = decode_answer(parameters)?;
    let connection = server.connect().await?;
    let feeds = connection.feeds().await?;
    let snapshot = feeds.agents(false).await;
    feeds.close().await;
    let snapshot = snapshot?;
    let (host, agent) = find(&snapshot, &conversation).ok_or_else(|| {
        ToolError::Refused(format!(
            "no live agent has conversation {conversation}; list them with agent_find"
        ))
    })?;
    check(agent, revision)?;
    let request = AgentAnswerRequest {
        host: host.cloned(),
        thread: agent.thread.clone(),
        revision,
        answer,
    };
    connection
        .client
        .agents()
        .answer_agent(host_request(pb::AnswerAgentRequest::from(&request)))
        .await
        .map_err(ToolError::rpc)?;
    Ok(format!(
        "answered {conversation} at revision {}; agent_find shows its next state\n",
        revision.get()
    ))
}

fn decode_answer(parameters: Parameters) -> Result<AgentAnswer, ToolError> {
    let invalid = |message: &str| ToolError::InvalidInput(message.to_owned());
    match (parameters.answer, parameters.option, parameters.questions) {
        (AnswerKind::Option, Some(option), None) => Ok(AgentAnswer::Option(option)),
        (AnswerKind::Option, None, _) => Err(invalid("answer=option needs option")),
        (AnswerKind::Questions, None, Some(questions)) => {
            let answers = questions
                .into_iter()
                .map(|answer| {
                    let free = answer
                        .text
                        .map(AgentFreeAnswer::try_new)
                        .transpose()
                        .map_err(|error| ToolError::InvalidInput(error.to_string()))?;
                    AgentQuestionAnswer::try_new(answer.options, free)
                        .map_err(|error| ToolError::InvalidInput(error.to_string()))
                })
                .collect::<Result<Vec<_>, _>>()?;
            AgentQuestionAnswers::try_new(answers)
                .map(AgentAnswer::Questions)
                .map_err(|error| ToolError::InvalidInput(error.to_string()))
        }
        (AnswerKind::Questions, _, None) => Err(invalid("answer=questions needs questions")),
        (AnswerKind::Allow, None, None) => Ok(AgentAnswer::AllowOnce),
        (AnswerKind::Deny, None, None) => Ok(AgentAnswer::Deny),
        (AnswerKind::Retry, None, None) => Ok(AgentAnswer::Retry),
        (AnswerKind::Allow | AnswerKind::Deny | AnswerKind::Retry, ..)
        | (AnswerKind::Option | AnswerKind::Questions, Some(_), Some(_)) => Err(invalid(
            "give option only with answer=option and questions only with answer=questions",
        )),
    }
}

/// The live agent of `conversation`, with the configured host that runs it.
fn find<'a>(
    snapshot: &'a AgentsSnapshot,
    conversation: &AgentConversationId,
) -> Option<(Option<&'a RemoteHost>, &'a AgentStatus)> {
    let local = snapshot.local.as_slice().iter().map(|agent| (None, agent));
    let remote = snapshot.remote_hosts.iter().flat_map(|host| {
        let agents = match &host.observation {
            RemoteHostAgentsObservation::Observed(agents) => agents.as_slice(),
            RemoteHostAgentsObservation::Pending | RemoteHostAgentsObservation::Unreachable(_) => {
                &[]
            }
        };
        agents.iter().map(move |agent| (Some(&host.host), agent))
    });
    local
        .chain(remote)
        .find(|(_, agent)| &agent.thread.conversation == conversation)
}

/// Refuses what the server would refuse, with what the agent can do instead.
fn check(agent: &AgentStatus, revision: AgentActivityRevision) -> Result<(), ToolError> {
    if agent.thread.harness != AgentHarness::ClaudeCode {
        return Err(ToolError::Refused(format!(
            "{} runs in {}, whose prompts mimux cannot answer; answer it in session {}",
            agent.thread.conversation,
            agent.thread.harness.agent_name(),
            agent.session
        )));
    }
    if agent.activity_revision != revision {
        return Err(ToolError::Refused(format!(
            "{} is at revision {} ({}), not {}; read it again with agent_find",
            agent.thread.conversation,
            agent.activity_revision.get(),
            vocabulary::agent_state(agent),
            revision.get()
        )));
    }
    if agent.typed_answer.is_some() {
        return Err(ToolError::Refused(format!(
            "an answer was already typed into {}'s question dialog, which is still open; read \
             the pane with session_read and finish the dialog with session_send",
            agent.thread.conversation
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parameters(
        answer: AnswerKind,
        option: Option<u8>,
        questions: Option<Vec<QuestionAnswer>>,
    ) -> Parameters {
        Parameters {
            conversation: "c-1".to_owned(),
            revision: 3,
            answer,
            option,
            questions,
        }
    }

    #[test]
    fn answers_take_structured_question_answers_and_refuse_stray_fields() {
        let questions = vec![
            QuestionAnswer {
                options: vec![1],
                text: None,
            },
            QuestionAnswer {
                options: vec![0, 2],
                text: Some("Peas, early".to_owned()),
            },
        ];
        let decoded = decode_answer(parameters(AnswerKind::Questions, None, Some(questions)));
        assert!(
            matches!(&decoded, Ok(AgentAnswer::Questions(answers))
                if answers.as_slice()[1].options() == [0, 2]
                    && answers.as_slice()[1].free().map(AsRef::as_ref) == Some("Peas, early")),
            "{decoded:?}"
        );

        assert!(matches!(
            decode_answer(parameters(AnswerKind::Option, Some(2), None)),
            Ok(AgentAnswer::Option(2))
        ));
        for refused in [
            parameters(AnswerKind::Option, None, None),
            parameters(AnswerKind::Allow, Some(1), None),
            parameters(AnswerKind::Questions, None, Some(Vec::new())),
            parameters(
                AnswerKind::Questions,
                None,
                Some(vec![QuestionAnswer {
                    options: Vec::new(),
                    text: None,
                }]),
            ),
        ] {
            assert!(
                matches!(decode_answer(refused), Err(ToolError::InvalidInput(_))),
                "an invalid answer decoded"
            );
        }
    }

    #[test]
    fn codex_agents_moved_revisions_and_typed_answers_are_refused_before_the_server_is_asked() {
        let agent = |harness, revision| AgentStatus {
            thread: mimux_models::agents::AgentThreadKey {
                harness,
                conversation: AgentConversationId::try_new("c-1".to_owned()).unwrap(),
            },
            activity_revision: AgentActivityRevision::new(revision),
            ..crate::fixtures::agent(
                "c-1",
                "mux",
                3,
                mimux_models::agents::AgentActivity::Working,
            )
        };
        let revision = AgentActivityRevision::new(3);

        assert!(check(&agent(AgentHarness::ClaudeCode, 3), revision).is_ok());
        let refusal = |agent| match check(&agent, revision) {
            Err(ToolError::Refused(message)) => message,
            other => format!("{other:?}"),
        };
        assert_eq!(
            refusal(agent(AgentHarness::Codex, 3)),
            "c-1 runs in Codex, whose prompts mimux cannot answer; answer it in session mux"
        );
        assert_eq!(
            refusal(agent(AgentHarness::ClaudeCode, 4)),
            "c-1 is at revision 4 (working), not 3; read it again with agent_find"
        );
        assert_eq!(
            refusal(AgentStatus {
                typed_answer: Some(mimux_models::agents::AgentTypedAnswer::new(
                    mimux_models::agents::AgentTime::from_unix_micros(1)
                )),
                ..agent(AgentHarness::ClaudeCode, 3)
            }),
            "an answer was already typed into c-1's question dialog, which is still open; read \
             the pane with session_read and finish the dialog with session_send"
        );
    }
}
