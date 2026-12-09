use mimux_wire::pb::{
    ErrorReason, GetPhoneCardRequest, GetPhoneCardResponse, TurnOffPhoneCardRequest,
    TurnOffPhoneCardResponse, TurnOnPhoneCardRequest, TurnOnPhoneCardResponse,
    phone_card_service_server::PhoneCardService,
};
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{error_detail, status},
    phone_card::{PHONE_CARD_UNCONFIGURED_MESSAGE, PhoneCardSwitchError},
    state::AppState,
};

#[derive(Clone)]
pub(super) struct PhoneCardApi {
    state: AppState,
}

impl PhoneCardApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[tonic::async_trait]
impl PhoneCardService for PhoneCardApi {
    async fn get_phone_card(
        &self,
        _request: Request<GetPhoneCardRequest>,
    ) -> Result<Response<GetPhoneCardResponse>, Status> {
        Ok(Response::new(GetPhoneCardResponse {
            state: Some(self.state.phone_card.state().await.into()),
        }))
    }

    async fn turn_on_phone_card(
        &self,
        _request: Request<TurnOnPhoneCardRequest>,
    ) -> Result<Response<TurnOnPhoneCardResponse>, Status> {
        let state = self.state.phone_card.turn_on().await.map_err(refusal)?;
        Ok(Response::new(TurnOnPhoneCardResponse {
            state: Some(state.into()),
        }))
    }

    async fn turn_off_phone_card(
        &self,
        _request: Request<TurnOffPhoneCardRequest>,
    ) -> Result<Response<TurnOffPhoneCardResponse>, Status> {
        let state = self.state.phone_card.turn_off().await.map_err(refusal)?;
        Ok(Response::new(TurnOffPhoneCardResponse {
            state: Some(state.into()),
        }))
    }
}

fn refusal(error: PhoneCardSwitchError) -> Status {
    match error {
        PhoneCardSwitchError::Unconfigured => status(
            Code::FailedPrecondition,
            PHONE_CARD_UNCONFIGURED_MESSAGE.as_str(),
            error_detail(ErrorReason::PhoneCardUnconfigured),
        ),
        PhoneCardSwitchError::Busy => status(
            Code::ResourceExhausted,
            "too many phone card requests are pending",
            error_detail(ErrorReason::Busy),
        ),
        PhoneCardSwitchError::Stopping => Status::unavailable("mimux-server is stopping"),
    }
}
