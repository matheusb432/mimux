use futures_util::future::{AbortHandle, Abortable};
use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use mimux_client::{MimuxClient, request};
use mimux_i18n::use_i18n;
use mimux_models::connections::{ConnectionLabel, PairingCredential, PairingGrant, PairingState};
use mimux_wire::pb;
use num_traits::ToPrimitive as _;

#[component]
pub(super) fn PairingCode(grant: PairingGrant, on_paired: Callback<()>) -> impl IntoView {
    let i18n = use_i18n();
    let url = grant.url();
    let code = grant.credential.expose().to_owned();
    let progress = RwSignal::new(PairingProgress::Waiting);
    subscribe_pairing(
        grant.credential,
        grant.expires_at_unix_seconds,
        progress,
        on_paired,
    );
    let remaining = pairing_remaining_seconds(grant.expires_at_unix_seconds);
    let svg = qrcode::QrCode::new(url.as_bytes())
        .map(|code| code.render::<qrcode::render::svg::Color>().build())
        .ok();
    view! {
        <div class="connection-pairing" data-testid="pairing-code">
            <p class="connection-address">{grant.origin.as_str().to_owned()}</p>
            <Show when=move || matches!(progress.get(), PairingProgress::Paired(_))>
                <p role="status" class="connection-success" data-testid="pairing-complete">
                    {move || match progress.get() {
                        PairingProgress::Paired(label) => {
                            t_string!(i18n, connections.paired, device = label.as_str())
                        }
                        _ => String::new(),
                    }}
                </p>
            </Show>
            <Show
                when=move || {
                    remaining.get() > 0
                        && matches!(
                            progress.get(),
                            PairingProgress::Waiting | PairingProgress::Disconnected
                        )
                }
                fallback=move || {
                    view! {
                        <Show when=move || !matches!(progress.get(), PairingProgress::Paired(_))>
                            <p role="status" class="connection-description">
                                {move || {
                                    if progress.get() == PairingProgress::Expired {
                                        t_string!(i18n, connections.code_expired)
                                    } else {
                                        t_string!(i18n, connections.code_unavailable)
                                    }
                                }}
                            </p>
                        </Show>
                    }
                }
            >
                <div class="connection-pairing-layout">
                    <div class="connection-pairing-instructions">
                        <p class="connection-heading">{t_string!(i18n, connections.enter_code)}</p>
                        <p class="connection-pairing-digits" data-testid="pairing-digits">
                            {code.clone()}
                        </p>
                        <p class="connection-description">
                            {t_string!(i18n, connections.code_instructions)}
                        </p>
                        <p class="connection-description">
                            {move || {
                                t_string!(
                                    i18n, connections.expires, time = format!("{}:{:02}", remaining.get() / 60, remaining.get() % 60)
                                )
                            }}
                        </p>
                    </div>
                    {svg
                        .clone()
                        .map(|svg| {
                            view! {
                                <div
                                    class="connection-qr"
                                    role="img"
                                    aria-label=t_string!(i18n, connections.qr_label)
                                    inner_html=svg
                                ></div>
                            }
                        })}
                </div>
                <Show when=move || progress.get() == PairingProgress::Disconnected>
                    <p role="status" class="connection-description">
                        {t_string!(i18n, connections.pairing_retry)}
                    </p>
                </Show>
                <details>
                    <summary class="connection-details-toggle">
                        {t_string!(i18n, connections.pairing_link)}
                    </summary>
                    <p class="connection-address" data-testid="pairing-url">
                        {url.clone()}
                    </p>
                </details>
            </Show>
        </div>
    }
}

fn pairing_remaining_seconds(expires_at: i64) -> ReadSignal<i64> {
    let remaining = RwSignal::new(0_i64);
    let update = move || {
        remaining.set(expires_at.saturating_sub(now_seconds()).max(0));
    };
    update();
    let timer = set_interval_with_handle(update, std::time::Duration::from_secs(1)).ok();
    on_cleanup(move || {
        if let Some(timer) = timer {
            timer.clear();
        }
    });
    remaining.read_only()
}

fn now_seconds() -> i64 {
    (js_sys::Date::now() / 1000.0).to_i64().unwrap_or(0)
}

#[derive(Clone, PartialEq, Eq)]
enum PairingProgress {
    Waiting,
    Paired(ConnectionLabel),
    Expired,
    Unavailable,
    Disconnected,
}

impl PairingProgress {
    /// Decodes one server pairing status, or `None` when the server sent an invalid status.
    fn decode(status: Option<pb::PairingStatus>) -> Option<Self> {
        Some(match PairingState::try_from(status?).ok()? {
            PairingState::Pending { .. } => Self::Waiting,
            PairingState::Paired { label, .. } => Self::Paired(label),
            PairingState::Expired => Self::Expired,
            PairingState::Unavailable => Self::Unavailable,
        })
    }
}

async fn watch_pairing(
    client: MimuxClient,
    credential: PairingCredential,
    expires_at: i64,
    progress: RwSignal<PairingProgress>,
    on_paired: Callback<()>,
) {
    let remaining_ms =
        u32::try_from(expires_at.saturating_sub(now_seconds()).clamp(0, 900) * 1000).unwrap_or(0);
    let operation = async {
        let response = crate::shared::streaming::Updates::open(
            client.clone(),
            crate::shared::streaming::StreamOpener::new(),
            pb::stream_open::Request::Pairing(pb::WatchPairingRequest {
                credential: credential.expose().to_owned(),
            }),
        )
        .await;
        if let Ok(response) = response
            && consume_pairing(response, progress, on_paired).await
        {
            return;
        }
        poll_pairing(client, credential, progress, on_paired).await;
    };
    let timeout = gloo_timers::future::TimeoutFuture::new(remaining_ms);
    futures_util::pin_mut!(operation, timeout);
    if matches!(
        futures_util::future::select(operation, timeout).await,
        futures_util::future::Either::Right(_)
    ) {
        progress.set(PairingProgress::Expired);
    }
}

async fn poll_pairing(
    client: MimuxClient,
    credential: PairingCredential,
    progress: RwSignal<PairingProgress>,
    on_paired: Callback<()>,
) {
    loop {
        let mut client = client.connections();
        let operation = client.get_pairing_status(request(pb::GetPairingStatusRequest {
            credential: credential.expose().to_owned(),
        }));
        let timeout = gloo_timers::future::TimeoutFuture::new(5_000);
        futures_util::pin_mut!(operation, timeout);
        let next = match futures_util::future::select(operation, timeout).await {
            futures_util::future::Either::Left((Ok(response), _)) => {
                PairingProgress::decode(response.into_inner().status)
                    .unwrap_or(PairingProgress::Disconnected)
            }
            // Retrying cannot succeed once the server rejected the code or this browser.
            futures_util::future::Either::Left((Err(status), _))
                if matches!(
                    status.code(),
                    tonic::Code::InvalidArgument
                        | tonic::Code::Unauthenticated
                        | tonic::Code::PermissionDenied
                ) =>
            {
                PairingProgress::Unavailable
            }
            _ => PairingProgress::Disconnected,
        };
        if update_progress(next, progress, on_paired) {
            return;
        }
        gloo_timers::future::TimeoutFuture::new(2_000).await;
    }
}

fn subscribe_pairing(
    credential: PairingCredential,
    expires_at: i64,
    progress: RwSignal<PairingProgress>,
    on_paired: Callback<()>,
) {
    let client = expect_context::<MimuxClient>();
    let (abort, registration) = AbortHandle::new_pair();
    on_cleanup(move || abort.abort());
    let subscription = StoredValue::new_local(Some((client, credential, registration)));
    Effect::new(move || {
        let Some((client, credential, registration)) =
            subscription.try_update_value(Option::take).flatten()
        else {
            return;
        };
        spawn_local(async move {
            let _ = Abortable::new(
                Box::pin(watch_pairing(
                    client, credential, expires_at, progress, on_paired,
                )),
                registration,
            )
            .await;
        });
    });
}

async fn consume_pairing(
    mut updates: crate::shared::streaming::Updates<pb::WatchPairingResponse>,
    progress: RwSignal<PairingProgress>,
    on_paired: Callback<()>,
) -> bool {
    while let Ok(Some(update)) = updates.message().await {
        let Some(next) = PairingProgress::decode(update.status) else {
            break;
        };
        if update_progress(next, progress, on_paired) {
            return true;
        }
    }
    false
}

fn update_progress(
    next: PairingProgress,
    progress: RwSignal<PairingProgress>,
    on_paired: Callback<()>,
) -> bool {
    let paired = matches!(next, PairingProgress::Paired(_));
    let terminal = !matches!(
        next,
        PairingProgress::Waiting | PairingProgress::Disconnected
    );
    progress.set(next);
    if paired {
        on_paired.run(());
    }
    terminal
}
