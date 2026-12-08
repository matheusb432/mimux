use futures_util::future::{Either, select};
use gloo_timers::future::TimeoutFuture;
use mimux_client::{MimuxClient, request};
use mimux_wire::pb::{
    GetPushNotificationServerKeyRequest, RegisterPushSubscriptionRequest,
    UnregisterPushSubscriptionRequest,
};
use thiserror::Error;
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{NotificationPermission, PushEncryptionKeyName, PushSubscription};

use crate::shared::{error::log_warning, grpc::RequestError};

const SERVICE_WORKER_READY_TIMEOUT_MS: u32 = 5_000;

pub(crate) fn provide_registration_refresh(grpc_client: &MimuxClient) {
    let grpc_client = grpc_client.clone();
    leptos::task::spawn_local(async move {
        if let Err(error) = refresh_registration(&grpc_client).await
            && error != PushDeviceError::Unsupported
        {
            log_warning("refreshing the device push registration", error);
        }
    });
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum PushDeviceState {
    Unsupported,
    PermissionDenied,
    Subscribed,
    Unsubscribed,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub(crate) enum PushDeviceError {
    #[error("push notifications are unavailable in this browser")]
    Unsupported,
    #[error("notification permission was not granted")]
    PermissionDenied,
    #[error("the browser refused the push subscription")]
    Browser,
    #[error(transparent)]
    Request(#[from] RequestError),
}

impl From<JsValue> for PushDeviceError {
    fn from(_: JsValue) -> Self {
        Self::Browser
    }
}

pub(crate) async fn current_state() -> PushDeviceState {
    match push_manager().await {
        Err(_) => PushDeviceState::Unsupported,
        Ok(manager) => {
            if web_sys::Notification::permission() == NotificationPermission::Denied {
                return PushDeviceState::PermissionDenied;
            }
            match existing_subscription(&manager).await {
                Ok(Some(_)) => PushDeviceState::Subscribed,
                Ok(None) | Err(_) => PushDeviceState::Unsubscribed,
            }
        }
    }
}

pub(crate) async fn enable(grpc_client: &MimuxClient) -> Result<(), PushDeviceError> {
    let manager = push_manager().await?;
    let permission = JsFuture::from(web_sys::Notification::request_permission()?).await?;
    if permission.as_string().as_deref() != Some("granted") {
        return Err(PushDeviceError::PermissionDenied);
    }
    let subscription = match existing_subscription(&manager).await? {
        Some(subscription) => subscription,
        None => subscribe_new(grpc_client, &manager).await?,
    };
    register(grpc_client, &subscription).await
}

async fn subscribe_new(
    grpc_client: &MimuxClient,
    manager: &web_sys::PushManager,
) -> Result<PushSubscription, PushDeviceError> {
    let server_key = grpc_client
        .push_notifications()
        .get_push_notification_server_key(request(GetPushNotificationServerKeyRequest {}))
        .await
        .map_err(RequestError::from)?
        .into_inner()
        .vapid_public_key;
    let options = web_sys::PushSubscriptionOptionsInit::new();
    options.set_user_visible_only(true);
    options.set_application_server_key_opt_u8_array(Some(&js_sys::Uint8Array::from(
        server_key.as_slice(),
    )));
    Ok(JsFuture::from(manager.subscribe_with_options(&options)?)
        .await?
        .dyn_into::<PushSubscription>()?)
}

pub(crate) async fn disable(grpc_client: &MimuxClient) -> Result<(), PushDeviceError> {
    let manager = push_manager().await?;
    let Some(subscription) = existing_subscription(&manager).await? else {
        return Ok(());
    };
    grpc_client
        .push_notifications()
        .unregister_push_subscription(request(UnregisterPushSubscriptionRequest {
            endpoint: subscription.endpoint(),
        }))
        .await
        .map_err(RequestError::from)?;
    JsFuture::from(subscription.unsubscribe()?).await?;
    Ok(())
}

/// Ends this browser's push subscription without telling a box: the push service then refuses
/// its endpoint, and each box drops the endpoint at its next send.
pub(crate) async fn unsubscribe_without_box() -> Result<(), PushDeviceError> {
    let manager = push_manager().await?;
    if let Some(subscription) = existing_subscription(&manager).await? {
        JsFuture::from(subscription.unsubscribe()?).await?;
    }
    Ok(())
}

pub(crate) async fn refresh_registration(grpc_client: &MimuxClient) -> Result<(), PushDeviceError> {
    let manager = push_manager().await?;
    match existing_subscription(&manager).await? {
        Some(subscription) => register(grpc_client, &subscription).await,
        None => Ok(()),
    }
}

async fn register(
    grpc_client: &MimuxClient,
    subscription: &PushSubscription,
) -> Result<(), PushDeviceError> {
    let app_origin = web_sys::window()
        .ok_or(PushDeviceError::Unsupported)?
        .location()
        .origin()?;
    grpc_client
        .push_notifications()
        .register_push_subscription(request(RegisterPushSubscriptionRequest {
            endpoint: subscription.endpoint(),
            app_origin,
            p256dh: subscription_key(subscription, PushEncryptionKeyName::P256dh)?,
            auth: subscription_key(subscription, PushEncryptionKeyName::Auth)?,
        }))
        .await
        .map_err(RequestError::from)?;
    Ok(())
}

fn subscription_key(
    subscription: &PushSubscription,
    name: PushEncryptionKeyName,
) -> Result<Vec<u8>, PushDeviceError> {
    let buffer = subscription
        .get_key(name)?
        .ok_or(PushDeviceError::Browser)?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

async fn push_manager() -> Result<web_sys::PushManager, PushDeviceError> {
    let window = web_sys::window().ok_or(PushDeviceError::Unsupported)?;
    if js_sys::Reflect::get(&window, &JsValue::from_str("Notification"))?.is_undefined()
        || js_sys::Reflect::get(&window, &JsValue::from_str("PushManager"))?.is_undefined()
    {
        return Err(PushDeviceError::Unsupported);
    }
    let container = window.navigator().service_worker();
    let registration = JsFuture::from(
        container
            .ready()
            .map_err(|_| PushDeviceError::Unsupported)?,
    );
    let timeout = TimeoutFuture::new(SERVICE_WORKER_READY_TIMEOUT_MS);
    futures_util::pin_mut!(registration, timeout);
    let registration = match select(registration, timeout).await {
        Either::Left((result, _)) => result.map_err(|_| PushDeviceError::Unsupported)?,
        Either::Right(_) => return Err(PushDeviceError::Unsupported),
    }
    .dyn_into::<web_sys::ServiceWorkerRegistration>()
    .map_err(|_| PushDeviceError::Unsupported)?;
    registration
        .push_manager()
        .map_err(|_| PushDeviceError::Unsupported)
}

async fn existing_subscription(
    manager: &web_sys::PushManager,
) -> Result<Option<PushSubscription>, PushDeviceError> {
    let value = JsFuture::from(manager.get_subscription()?).await?;
    if value.is_null() || value.is_undefined() {
        return Ok(None);
    }
    Ok(Some(value.dyn_into::<PushSubscription>()?))
}
