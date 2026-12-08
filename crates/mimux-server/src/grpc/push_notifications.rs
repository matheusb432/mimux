use mimux_application::push_notifications::{
    ensure_push_vapid_key::{self, EnsurePushVapidKey, EnsurePushVapidKeyError},
    register_push_subscription::{self, RegisterPushSubscription, RegisterPushSubscriptionError},
    unregister_push_subscription::{
        self, UnregisterPushSubscription, UnregisterPushSubscriptionError,
    },
};
use mimux_models::{PushAppOrigin, PushSubscription, PushSubscriptionEndpoint};
use mimux_wire::pb::{
    ErrorReason, GetPushNotificationServerKeyRequest, GetPushNotificationServerKeyResponse,
    RegisterPushSubscriptionRequest, RegisterPushSubscriptionResponse, ReportDeskPresenceRequest,
    ReportDeskPresenceResponse, UnregisterPushSubscriptionRequest,
    UnregisterPushSubscriptionResponse, push_notification_service_server::PushNotificationService,
};
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{
        acquire_database_connection, error_detail, invalid_argument, logged_status, require_host,
        status,
    },
    state::{AppState, CommittedChange},
};

#[derive(Clone)]
pub(super) struct PushNotificationApi {
    state: AppState,
}

impl PushNotificationApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[tonic::async_trait]
impl PushNotificationService for PushNotificationApi {
    async fn get_push_notification_server_key(
        &self,
        _request: Request<GetPushNotificationServerKeyRequest>,
    ) -> Result<Response<GetPushNotificationServerKeyResponse>, Status> {
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let key_pair =
            ensure_push_vapid_key::execute(EnsurePushVapidKey, &mut connection, &self.state.push)
                .await
                .map_err(|error| ensure_push_vapid_key_status(&error))?;
        Ok(Response::new(GetPushNotificationServerKeyResponse {
            vapid_public_key: key_pair.public_key().to_vec(),
        }))
    }

    async fn register_push_subscription(
        &self,
        request: Request<RegisterPushSubscriptionRequest>,
    ) -> Result<Response<RegisterPushSubscriptionResponse>, Status> {
        // Subscriptions belong to the machine, and their notifications show on a locked phone.
        if request
            .extensions()
            .get::<crate::connections::ConnectionAccess>()
            .is_some_and(|access| access.lock == crate::connections::AccessLock::Unlocked)
        {
            return Err(status(
                Code::PermissionDenied,
                "A device with a passcode cannot receive push notifications.",
                error_detail(ErrorReason::PushRefusedForPasscodeDevice),
            ));
        }
        let subscription = decode_subscription(request.into_inner())?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        register_push_subscription::execute(
            RegisterPushSubscription { subscription },
            &mut connection,
        )
        .await
        .map_err(|error| register_push_subscription_status(&error))?;
        self.state
            .committed_changes
            .publish(CommittedChange::PushSubscriptions);
        Ok(Response::new(RegisterPushSubscriptionResponse {}))
    }

    async fn unregister_push_subscription(
        &self,
        request: Request<UnregisterPushSubscriptionRequest>,
    ) -> Result<Response<UnregisterPushSubscriptionResponse>, Status> {
        let endpoint = decode_endpoint(request.into_inner().endpoint)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        unregister_push_subscription::execute(
            UnregisterPushSubscription { endpoint },
            &mut connection,
        )
        .await
        .map_err(|error| unregister_push_subscription_status(&error))?;
        self.state
            .committed_changes
            .publish(CommittedChange::PushSubscriptions);
        Ok(Response::new(UnregisterPushSubscriptionResponse {}))
    }

    /// Accepts a report from this computer's own credential, on a platform without terminal
    /// activity too, where nothing pushes.
    async fn report_desk_presence(
        &self,
        request: Request<ReportDeskPresenceRequest>,
    ) -> Result<Response<ReportDeskPresenceResponse>, Status> {
        require_host(&request, "only this computer reports its desk's presence")?;
        let presence = mimux_wire::decode_desk_presence(request.into_inner().presence)
            .map_err(|_| invalid_argument("presence"))?;
        if let Some(monitor) = &self.state.terminal_activity {
            monitor.report_desk_presence(presence);
        }
        Ok(Response::new(ReportDeskPresenceResponse {}))
    }
}

fn decode_endpoint(value: String) -> Result<PushSubscriptionEndpoint, Status> {
    PushSubscriptionEndpoint::try_new(value).map_err(|_| invalid_argument("endpoint"))
}

fn decode_subscription(
    request: RegisterPushSubscriptionRequest,
) -> Result<PushSubscription, Status> {
    let endpoint = decode_endpoint(request.endpoint)?;
    let app_origin =
        PushAppOrigin::try_new(request.app_origin).map_err(|_| invalid_argument("app_origin"))?;
    PushSubscription::try_new(endpoint, app_origin, &request.p256dh, &request.auth)
        .map_err(|_| invalid_argument("p256dh"))
}

fn ensure_push_vapid_key_status(error: &EnsurePushVapidKeyError) -> Status {
    logged_status(
        "preparing the push notification server key failed",
        error,
        Code::Internal,
        "push notification server key is unavailable",
        error_detail(ErrorReason::Unexpected),
    )
}

fn register_push_subscription_status(error: &RegisterPushSubscriptionError) -> Status {
    match error {
        RegisterPushSubscriptionError::TooMany => status(
            Code::ResourceExhausted,
            "too many push subscriptions are registered",
            error_detail(ErrorReason::PushSubscriptionsExhausted),
        ),
        RegisterPushSubscriptionError::Unexpected(_) => logged_status(
            "registering a push subscription failed",
            error,
            Code::Internal,
            "push subscription could not be saved",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn unregister_push_subscription_status(error: &UnregisterPushSubscriptionError) -> Status {
    logged_status(
        "unregistering a push subscription failed",
        error,
        Code::Internal,
        "push subscription could not be removed",
        error_detail(ErrorReason::Unexpected),
    )
}
