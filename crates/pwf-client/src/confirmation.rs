use std::{error::Error, future::Future, time::Duration};

use pwf_wire::pb;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::Status;

/// Covers the server's bounded wait for its task writers before it answers an immediate activation
/// or plans a preflight.
const FIRST_MESSAGE_WAIT_MAX: Duration = Duration::from_mins(1);
/// Covers the server's bounded wait for its task writers plus its own confirmed work.
const RESULT_WAIT_MAX: Duration = Duration::from_mins(1);
const REQUEST_BUFFER: usize = 2;

#[derive(Debug, Clone, PartialEq)]
pub enum Confirmation {
    DeleteNote(pb::DeleteNoteConfirmation),
    DeleteTask(pb::DeleteTaskConfirmation),
    ActivateTask(pb::ActivateTaskConfirmation),
}

/// Answers the preflight of a confirmation stream. Session dispatch has its own preflight because
/// nothing but a session prompt can answer it.
pub trait ConfirmationPrompt<Preflight = Confirmation>: Send + Sync + 'static {
    type Error: Error + Send + Sync + 'static;

    /// Collects the decision. The client drops this future when the stream ends first, so the
    /// implementation must leave its interaction in a safe state on drop.
    fn confirm(
        &self,
        confirmation: &Preflight,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send;

    /// Runs after acceptance and before the decision reaches the server. A failure aborts without
    /// sending the decision.
    fn after_acceptance(
        &self,
        _confirmation: &Preflight,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        std::future::ready(Ok(()))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfirmedRequestError<PromptError>
where
    PromptError: Error + 'static,
{
    /// The server answered with this status.
    #[error(transparent)]
    Operation(Status),
    /// The server never answered and had not been told to mutate, so nothing was written.
    #[error("pwf-server did not answer: {}", .0.message())]
    Unanswered(Status),
    /// The server stopped answering after the mutation could have started.
    #[error("pwf-server did not answer: {}", .0.message())]
    OutcomeUnknown(Status),
    /// The server answered with a malformed exchange.
    #[error("pwf-server broke the confirmation protocol: {0}")]
    Protocol(&'static str),
    #[error(transparent)]
    Prompt(PromptError),
}

/// One response message of a confirmation stream, decoded by the RPC's [`ConfirmationExchange`].
pub(crate) enum ConfirmationFrame<Preflight, Outcome> {
    Preflight(Box<Preflight>),
    Result(Outcome),
}

/// When the server may start mutating, which decides what a lost stream means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MutationStart {
    /// Only after an accepted decision; a result as the first message is a protocol violation.
    AfterAcceptance,
    /// Possibly as soon as it receives the start, answering with a result and no preflight.
    OnStart,
}

/// What differs between the RPCs that share the confirmation state machine.
pub(crate) struct ConfirmationExchange<Request, Response, Preflight, Outcome> {
    pub(crate) mutation_start: MutationStart,
    pub(crate) decision_request: fn(pb::ConfirmationDecision) -> Request,
    pub(crate) decode_response:
        fn(Response) -> Result<ConfirmationFrame<Preflight, Outcome>, &'static str>,
}

/// The response side of a confirmation stream. `next_message` must be cancel safe, because the
/// prompt races it.
pub(crate) trait ResponseMessages<Response>: Send {
    fn next_message(&mut self) -> impl Future<Output = Result<Option<Response>, Status>> + Send;
}

impl<Response: Send + 'static> ResponseMessages<Response> for tonic::Streaming<Response> {
    fn next_message(&mut self) -> impl Future<Output = Result<Option<Response>, Status>> + Send {
        self.message()
    }
}

#[derive(Clone, Copy)]
struct ResponseWaits {
    first_message_max: Duration,
    result_max: Duration,
}

/// Opens one confirmation stream and runs its preflight, decision, and result to the end.
pub(crate) async fn run_exchange<Request, Response, Preflight, Outcome, Prompt, Open, Opening>(
    exchange: ConfirmationExchange<Request, Response, Preflight, Outcome>,
    start: Request,
    open: Open,
    prompt: Prompt,
) -> Result<Outcome, ConfirmedRequestError<Prompt::Error>>
where
    Request: Send + 'static,
    Response: Send + 'static,
    Preflight: Sync,
    Prompt: ConfirmationPrompt<Preflight>,
    Open: FnOnce(ReceiverStream<Request>) -> Opening,
    Opening: Future<Output = Result<tonic::Response<tonic::Streaming<Response>>, Status>>,
{
    let (sender, receiver) = mpsc::channel(REQUEST_BUFFER);
    if sender.send(start).await.is_err() {
        return Err(ConfirmedRequestError::Unanswered(Status::unavailable(
            "the request stream closed before it opened",
        )));
    }
    let mut messages = open(ReceiverStream::new(receiver))
        .await
        .map_err(|status| lost_before_decision(exchange.mutation_start, status))?
        .into_inner();
    drive_exchange(
        &exchange,
        &sender,
        &mut messages,
        &prompt,
        ResponseWaits {
            first_message_max: FIRST_MESSAGE_WAIT_MAX,
            result_max: RESULT_WAIT_MAX,
        },
    )
    .await
}

async fn drive_exchange<Request, Response, Preflight, Outcome, Prompt, Messages>(
    exchange: &ConfirmationExchange<Request, Response, Preflight, Outcome>,
    sender: &mpsc::Sender<Request>,
    messages: &mut Messages,
    prompt: &Prompt,
    waits: ResponseWaits,
) -> Result<Outcome, ConfirmedRequestError<Prompt::Error>>
where
    Messages: ResponseMessages<Response>,
    Preflight: Sync,
    Prompt: ConfirmationPrompt<Preflight>,
{
    let first = tokio::time::timeout(waits.first_message_max, messages.next_message())
        .await
        .map_err(|_| {
            lost_before_decision(
                exchange.mutation_start,
                Status::deadline_exceeded("no preflight or result in time"),
            )
        })?
        .map_err(|status| lost_before_decision(exchange.mutation_start, status))?
        .ok_or_else(|| {
            lost_before_decision(
                exchange.mutation_start,
                Status::unavailable("the response stream closed before its preflight"),
            )
        })?;
    let confirmation = match (exchange.decode_response)(first)
        .map_err(ConfirmedRequestError::Protocol)?
    {
        ConfirmationFrame::Preflight(confirmation) => confirmation,
        ConfirmationFrame::Result(outcome) if exchange.mutation_start == MutationStart::OnStart => {
            return Ok(outcome);
        }
        ConfirmationFrame::Result(_) => {
            return Err(ConfirmedRequestError::Protocol(
                "a result arrived before any confirmation",
            ));
        }
    };

    let confirmed = tokio::select! {
        biased;
        confirmed = prompt.confirm(&confirmation) => {
            confirmed.map_err(ConfirmedRequestError::Prompt)?
        }
        message = messages.next_message() => {
            return Err(stream_ended_before_decision(message));
        }
    };
    if confirmed {
        prompt
            .after_acceptance(&confirmation)
            .await
            .map_err(ConfirmedRequestError::Prompt)?;
    }

    let decision = (exchange.decision_request)(pb::ConfirmationDecision { confirmed });
    if sender.send(decision).await.is_err() {
        // The request side only closes once the response has ended, and its status says why.
        let message = tokio::time::timeout(waits.result_max, messages.next_message())
            .await
            .unwrap_or_else(|_| {
                Err(Status::deadline_exceeded(
                    "no status after the decision could not be sent",
                ))
            });
        return Err(stream_ended_before_decision(message));
    }

    let result = tokio::time::timeout(waits.result_max, messages.next_message())
        .await
        .map_err(|_| {
            lost_after_decision(
                confirmed,
                Status::deadline_exceeded("no result in time after the decision"),
            )
        })?
        .map_err(|status| lost_after_decision(confirmed, status))?
        .ok_or_else(|| {
            lost_after_decision(
                confirmed,
                Status::unavailable("the response stream closed before its result"),
            )
        })?;
    match (exchange.decode_response)(result).map_err(ConfirmedRequestError::Protocol)? {
        ConfirmationFrame::Result(outcome) => Ok(outcome),
        ConfirmationFrame::Preflight(_) => Err(ConfirmedRequestError::Protocol(
            "a second preflight arrived instead of the result",
        )),
    }
}

/// Classifies what the stream did while the prompt was open or the decision could not be sent.
/// The server had no decision yet, so it cannot have started a confirmed mutation.
fn stream_ended_before_decision<Response, PromptError>(
    message: Result<Option<Response>, Status>,
) -> ConfirmedRequestError<PromptError>
where
    PromptError: Error + 'static,
{
    match message {
        Ok(Some(_)) => {
            ConfirmedRequestError::Protocol("another message arrived before the decision")
        }
        Ok(None) => unanswered_or_operation(Status::unavailable(
            "the response stream closed before the decision",
        )),
        Err(status) => unanswered_or_operation(status),
    }
}

fn lost_before_decision<PromptError>(
    mutation_start: MutationStart,
    status: Status,
) -> ConfirmedRequestError<PromptError>
where
    PromptError: Error + 'static,
{
    match mutation_start {
        MutationStart::AfterAcceptance => unanswered_or_operation(status),
        MutationStart::OnStart => outcome_unknown_or_operation(status),
    }
}

fn lost_after_decision<PromptError>(
    confirmed: bool,
    status: Status,
) -> ConfirmedRequestError<PromptError>
where
    PromptError: Error + 'static,
{
    if confirmed {
        outcome_unknown_or_operation(status)
    } else {
        unanswered_or_operation(status)
    }
}

fn unanswered_or_operation<PromptError>(status: Status) -> ConfirmedRequestError<PromptError>
where
    PromptError: Error + 'static,
{
    if crate::error::is_unanswered(&status) {
        ConfirmedRequestError::Unanswered(status)
    } else {
        ConfirmedRequestError::Operation(status)
    }
}

fn outcome_unknown_or_operation<PromptError>(status: Status) -> ConfirmedRequestError<PromptError>
where
    PromptError: Error + 'static,
{
    if crate::error::is_unanswered(&status) {
        ConfirmedRequestError::OutcomeUnknown(status)
    } else {
        ConfirmedRequestError::Operation(status)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        convert::Infallible,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use super::*;

    const WAITS: ResponseWaits = ResponseWaits {
        first_message_max: Duration::from_secs(60),
        result_max: Duration::from_secs(90),
    };

    /// Stands in for a response stream, with the exact statuses and closes a server can produce.
    struct ScriptedMessages(mpsc::Receiver<Result<Message, Status>>);

    impl ResponseMessages<Message> for ScriptedMessages {
        async fn next_message(&mut self) -> Result<Option<Message>, Status> {
            self.0.recv().await.transpose()
        }
    }

    #[derive(Debug)]
    enum Message {
        Preflight,
        Result,
        Malformed,
    }

    fn exchange(
        mutation_start: MutationStart,
    ) -> ConfirmationExchange<bool, Message, Confirmation, &'static str> {
        ConfirmationExchange {
            mutation_start,
            decision_request: |decision| decision.confirmed,
            decode_response: |message| match message {
                Message::Preflight => Ok(ConfirmationFrame::Preflight(Box::new(
                    Confirmation::DeleteNote(pb::DeleteNoteConfirmation::default()),
                ))),
                Message::Result => Ok(ConfirmationFrame::Result("done")),
                Message::Malformed => Err("malformed"),
            },
        }
    }

    #[derive(Clone)]
    struct CountingPrompt {
        answer: Answer,
        prompts: Arc<AtomicUsize>,
        preparations: Arc<AtomicUsize>,
    }

    #[derive(Clone, Copy)]
    enum Answer {
        Accept,
        Decline,
        Never,
    }

    impl CountingPrompt {
        fn new(answer: Answer) -> Self {
            Self {
                answer,
                prompts: Arc::default(),
                preparations: Arc::default(),
            }
        }

        fn prompts(&self) -> usize {
            self.prompts.load(Ordering::SeqCst)
        }

        fn preparations(&self) -> usize {
            self.preparations.load(Ordering::SeqCst)
        }
    }

    impl ConfirmationPrompt for CountingPrompt {
        type Error = Infallible;

        async fn confirm(&self, _confirmation: &Confirmation) -> Result<bool, Infallible> {
            self.prompts.fetch_add(1, Ordering::SeqCst);
            match self.answer {
                Answer::Accept => Ok(true),
                Answer::Decline => Ok(false),
                Answer::Never => std::future::pending().await,
            }
        }

        fn after_acceptance(
            &self,
            _confirmation: &Confirmation,
        ) -> impl Future<Output = Result<(), Infallible>> + Send {
            self.preparations.fetch_add(1, Ordering::SeqCst);
            std::future::ready(Ok(()))
        }
    }

    fn answered(code: tonic::Code) -> Status {
        let mut status = Status::new(code, "answered");
        status.metadata_mut().insert(
            "pwf-server-version",
            tonic::metadata::MetadataValue::from_static(env!("CARGO_PKG_VERSION")),
        );
        status
    }

    struct Script {
        mutation_start: MutationStart,
        messages: Vec<Result<Message, Status>>,
        /// Keeps the stream open and silent after the scripted messages instead of closing it.
        hang: bool,
        close_requests: bool,
        answer: Answer,
    }

    impl Script {
        fn new(messages: Vec<Result<Message, Status>>, answer: Answer) -> Self {
            Self {
                mutation_start: MutationStart::AfterAcceptance,
                messages,
                hang: false,
                close_requests: false,
                answer,
            }
        }

        async fn run(
            self,
        ) -> (
            Result<&'static str, ConfirmedRequestError<Infallible>>,
            CountingPrompt,
            Vec<bool>,
        ) {
            let (message_sender, receiver) = mpsc::channel(8);
            for message in self.messages {
                message_sender.send(message).await.unwrap();
            }
            let held_open = self.hang.then_some(message_sender);
            let (request_sender, mut requests) = mpsc::channel(4);
            if self.close_requests {
                requests.close();
            }
            let prompt = CountingPrompt::new(self.answer);
            let result = drive_exchange(
                &exchange(self.mutation_start),
                &request_sender,
                &mut ScriptedMessages(receiver),
                &prompt,
                WAITS,
            )
            .await;
            drop(held_open);
            drop(request_sender);
            let mut decisions = Vec::new();
            while let Some(decision) = requests.recv().await {
                decisions.push(decision);
            }
            (result, prompt, decisions)
        }
    }

    #[tokio::test]
    async fn an_accepted_exchange_prepares_then_sends_the_decision_and_returns_the_result() {
        let (result, prompt, decisions) = Script::new(
            vec![Ok(Message::Preflight), Ok(Message::Result)],
            Answer::Accept,
        )
        .run()
        .await;
        assert_eq!(result.unwrap(), "done");
        assert_eq!((prompt.prompts(), prompt.preparations()), (1, 1));
        assert_eq!(decisions, [true]);
    }

    /// Accepts, then fails the post-acceptance work, as a worktree that cannot be created does.
    struct FailingPreparation;

    impl ConfirmationPrompt for FailingPreparation {
        type Error = std::io::Error;

        fn confirm(
            &self,
            _confirmation: &Confirmation,
        ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
            std::future::ready(Ok(true))
        }

        fn after_acceptance(
            &self,
            _confirmation: &Confirmation,
        ) -> impl Future<Output = Result<(), Self::Error>> + Send {
            std::future::ready(Err(std::io::Error::other("cannot prepare")))
        }
    }

    #[tokio::test]
    async fn a_failed_preparation_aborts_without_sending_the_decision() {
        let (message_sender, receiver) = mpsc::channel(8);
        message_sender.send(Ok(Message::Preflight)).await.unwrap();
        let (request_sender, mut requests) = mpsc::channel(4);

        let result = drive_exchange(
            &exchange(MutationStart::AfterAcceptance),
            &request_sender,
            &mut ScriptedMessages(receiver),
            &FailingPreparation,
            WAITS,
        )
        .await;

        assert!(matches!(result, Err(ConfirmedRequestError::Prompt(_))));
        drop(request_sender);
        assert_eq!(requests.recv().await, None);
    }

    #[tokio::test]
    async fn a_declined_exchange_skips_preparation() {
        let (result, prompt, decisions) = Script::new(
            vec![Ok(Message::Preflight), Ok(Message::Result)],
            Answer::Decline,
        )
        .run()
        .await;
        assert_eq!(result.unwrap(), "done");
        assert_eq!(prompt.preparations(), 0);
        assert_eq!(decisions, [false]);
    }

    #[tokio::test]
    async fn a_clean_close_after_acceptance_has_an_unknown_outcome() {
        let (result, ..) = Script::new(vec![Ok(Message::Preflight)], Answer::Accept)
            .run()
            .await;
        assert!(matches!(
            result,
            Err(ConfirmedRequestError::OutcomeUnknown(_))
        ));
    }

    #[tokio::test]
    async fn a_clean_close_after_declining_wrote_nothing() {
        let (result, ..) = Script::new(vec![Ok(Message::Preflight)], Answer::Decline)
            .run()
            .await;
        assert!(matches!(result, Err(ConfirmedRequestError::Unanswered(_))));
    }

    #[tokio::test]
    async fn transport_loss_after_acceptance_has_an_unknown_outcome_but_an_answer_does_not() {
        let (result, ..) = Script::new(
            vec![
                Ok(Message::Preflight),
                Err(Status::unavailable("connection reset")),
            ],
            Answer::Accept,
        )
        .run()
        .await;
        assert!(matches!(
            result,
            Err(ConfirmedRequestError::OutcomeUnknown(_))
        ));

        let (result, ..) = Script::new(
            vec![
                Ok(Message::Preflight),
                Err(answered(tonic::Code::Unavailable)),
            ],
            Answer::Accept,
        )
        .run()
        .await;
        assert!(matches!(
            result,
            Err(ConfirmedRequestError::Operation(status)) if status.code() == tonic::Code::Unavailable
        ));
    }

    #[tokio::test]
    async fn loss_before_the_preflight_is_unanswered_not_internal() {
        for messages in [
            vec![],
            vec![Err(Status::unavailable("connection reset"))],
            vec![Err(Status::unknown("h2 protocol error"))],
        ] {
            let (result, prompt, decisions) = Script::new(messages, Answer::Accept).run().await;
            assert!(matches!(result, Err(ConfirmedRequestError::Unanswered(_))));
            assert_eq!(prompt.prompts(), 0);
            assert_eq!(decisions, Vec::<bool>::new());
        }
    }

    #[tokio::test]
    async fn a_server_answer_before_the_preflight_stays_an_operation_error() {
        let (result, ..) = Script::new(vec![Err(answered(tonic::Code::NotFound))], Answer::Accept)
            .run()
            .await;
        assert!(matches!(
            result,
            Err(ConfirmedRequestError::Operation(status)) if status.code() == tonic::Code::NotFound
        ));
    }

    #[tokio::test]
    async fn a_result_as_the_first_message_cannot_skip_confirmation() {
        let (result, prompt, decisions) = Script::new(vec![Ok(Message::Result)], Answer::Accept)
            .run()
            .await;
        assert!(matches!(result, Err(ConfirmedRequestError::Protocol(_))));
        assert_eq!(prompt.prompts(), 0);
        assert_eq!(decisions, Vec::<bool>::new());
    }

    #[tokio::test]
    async fn an_operation_that_mutates_on_start_may_answer_without_a_preflight() {
        let mut script = Script::new(vec![Ok(Message::Result)], Answer::Accept);
        script.mutation_start = MutationStart::OnStart;
        let (result, prompt, _) = script.run().await;
        assert_eq!(result.unwrap(), "done");
        assert_eq!(prompt.prompts(), 0);

        let mut script = Script::new(
            vec![Err(Status::unavailable("connection reset"))],
            Answer::Accept,
        );
        script.mutation_start = MutationStart::OnStart;
        let (result, ..) = script.run().await;
        assert!(matches!(
            result,
            Err(ConfirmedRequestError::OutcomeUnknown(_))
        ));
    }

    #[tokio::test]
    async fn malformed_messages_and_a_second_preflight_are_protocol_violations() {
        for messages in [
            vec![Ok(Message::Malformed)],
            vec![Ok(Message::Preflight), Ok(Message::Malformed)],
            vec![Ok(Message::Preflight), Ok(Message::Preflight)],
        ] {
            let (result, ..) = Script::new(messages, Answer::Accept).run().await;
            assert!(matches!(result, Err(ConfirmedRequestError::Protocol(_))));
        }
    }

    #[tokio::test]
    async fn stream_termination_cancels_an_open_prompt_before_any_preparation() {
        for (ending, expect_operation) in [
            (Err(answered(tonic::Code::DeadlineExceeded)), true),
            (Err(Status::unavailable("connection reset")), false),
        ] {
            let (result, prompt, decisions) =
                Script::new(vec![Ok(Message::Preflight), ending], Answer::Never)
                    .run()
                    .await;
            assert_eq!(
                matches!(result, Err(ConfirmedRequestError::Operation(_))),
                expect_operation
            );
            assert_eq!(
                matches!(result, Err(ConfirmedRequestError::Unanswered(_))),
                !expect_operation
            );
            assert_eq!(prompt.preparations(), 0);
            assert_eq!(decisions, Vec::<bool>::new());
        }
    }

    #[tokio::test]
    async fn a_clean_close_or_stray_message_cancels_an_open_prompt() {
        let (result, ..) = Script::new(vec![Ok(Message::Preflight)], Answer::Never)
            .run()
            .await;
        assert!(matches!(result, Err(ConfirmedRequestError::Unanswered(_))));

        let (result, ..) = Script::new(
            vec![Ok(Message::Preflight), Ok(Message::Result)],
            Answer::Never,
        )
        .run()
        .await;
        assert!(matches!(result, Err(ConfirmedRequestError::Protocol(_))));
    }

    #[tokio::test]
    async fn a_failed_decision_send_surfaces_the_servers_status() {
        let mut script = Script::new(
            vec![
                Ok(Message::Preflight),
                Err(answered(tonic::Code::DeadlineExceeded)),
            ],
            Answer::Accept,
        );
        script.close_requests = true;
        let (result, ..) = script.run().await;
        assert!(matches!(
            result,
            Err(ConfirmedRequestError::Operation(status))
                if status.code() == tonic::Code::DeadlineExceeded
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn result_and_first_message_waits_are_bounded() {
        let mut silent_result = Script::new(vec![Ok(Message::Preflight)], Answer::Accept);
        silent_result.hang = true;
        let (result, ..) = silent_result.run().await;
        assert!(matches!(
            result,
            Err(ConfirmedRequestError::OutcomeUnknown(status))
                if status.code() == tonic::Code::DeadlineExceeded
        ));

        let mut declined = Script::new(vec![Ok(Message::Preflight)], Answer::Decline);
        declined.hang = true;
        let (result, ..) = declined.run().await;
        assert!(matches!(result, Err(ConfirmedRequestError::Unanswered(_))));

        let mut silent_preflight = Script::new(vec![], Answer::Accept);
        silent_preflight.hang = true;
        let (result, prompt, _) = silent_preflight.run().await;
        assert!(matches!(result, Err(ConfirmedRequestError::Unanswered(_))));
        assert_eq!(prompt.prompts(), 0);
    }
}
