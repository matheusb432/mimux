use pwf_wire::pb::{self, note_service_client::NoteServiceClient};

use crate::{
    ClientError, PolicyChannel, RequestPolicy,
    confirmation::{
        Confirmation, ConfirmationExchange, ConfirmationFrame, ConfirmationPrompt,
        ConfirmedRequestError, MutationStart, run_exchange,
    },
};

#[derive(Clone)]
pub struct NoteClient {
    channel: tonic::transport::Channel,
    request_policy: RequestPolicy,
}

impl NoteClient {
    pub(crate) fn new(channel: tonic::transport::Channel, request_policy: RequestPolicy) -> Self {
        Self {
            channel,
            request_policy,
        }
    }

    pub async fn add_note(
        &self,
        request: pb::AddNoteRequest,
    ) -> Result<pb::AddNoteResponse, ClientError> {
        self.client()
            .add_note(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, None))
    }

    pub async fn list_notes(
        &self,
        request: pb::ListNotesRequest,
    ) -> Result<pb::ListNotesResponse, ClientError> {
        self.client()
            .list_notes(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(Into::into)
    }

    pub async fn delete_note<Prompt>(
        &self,
        request: pb::DeleteNoteStart,
        prompt: Prompt,
    ) -> Result<pb::DeleteNoteResult, ConfirmedRequestError<Prompt::Error>>
    where
        Prompt: ConfirmationPrompt,
    {
        let mut client = self.client();
        run_exchange(
            ConfirmationExchange {
                mutation_start: MutationStart::AfterAcceptance,
                decision_request: |decision| pb::DeleteNoteRequest {
                    value: Some(pb::delete_note_request::Value::Decision(decision)),
                },
                decode_response: decode_delete_note_response,
            },
            pb::DeleteNoteRequest {
                value: Some(pb::delete_note_request::Value::Start(request)),
            },
            |requests| async move { client.delete_note(requests).await },
            prompt,
        )
        .await
    }

    pub async fn update_note(
        &self,
        request: pb::UpdateNoteRequest,
    ) -> Result<pb::UpdateNoteResponse, ClientError> {
        self.client()
            .update_note(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, None))
    }

    fn client(&self) -> NoteServiceClient<PolicyChannel> {
        NoteServiceClient::with_interceptor(
            crate::release::ReleaseChannel(self.channel.clone()),
            self.request_policy.clone(),
        )
        .max_encoding_message_size(super::MAX_REQUEST_MESSAGE_SIZE)
        .max_decoding_message_size(super::MAX_RESPONSE_MESSAGE_SIZE)
    }
}

fn decode_delete_note_response(
    response: pb::DeleteNoteResponse,
) -> Result<ConfirmationFrame<Confirmation, pb::DeleteNoteResult>, &'static str> {
    match response.value {
        Some(pb::delete_note_response::Value::Preflight(preflight)) => Ok(
            ConfirmationFrame::Preflight(Box::new(Confirmation::DeleteNote(preflight))),
        ),
        Some(pb::delete_note_response::Value::Result(result)) => {
            Ok(ConfirmationFrame::Result(result))
        }
        None => Err("the note delete response is empty"),
    }
}
