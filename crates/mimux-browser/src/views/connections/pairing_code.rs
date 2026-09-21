use futures_util::future::{AbortHandle, Abortable};
use leptos::{prelude::*, task::spawn_local};
use mimux_client::MimuxClient;
use mimux_wire::{pb, pb::IssuePairingCredentialResponse};

#[component]
pub(super) fn PairingCode(
    grant: IssuePairingCredentialResponse,
    on_paired: Callback<()>,
) -> impl IntoView {
    let (address, code) = grant
        .url
        .split_once("/#pair=")
        .map(|(address, code)| (address.to_owned(), code.to_owned()))
        .unwrap_or_default();
    let progress = RwSignal::new(PairingProgress::Waiting);
    subscribe_pairing(
        code.clone(),
        grant.expires_at_unix_seconds,
        progress,
        on_paired,
    );
    let remaining = RwSignal::new(0_i64);
    let expires_at = grant.expires_at_unix_seconds;
    let update = move || {
        remaining.set((expires_at - now_seconds()).max(0));
    };
    update();
    let timer = set_interval_with_handle(update, std::time::Duration::from_secs(1)).ok();
    on_cleanup(move || {
        if let Some(timer) = timer {
            timer.clear();
        }
    });
    let svg = qrcode::QrCode::new(grant.url.as_bytes())
        .map(|code| code.render::<qrcode::render::svg::Color>().build())
        .ok();
    view! {
        <div class="connection-section" data-testid="pairing-code">
            <Show when=move || matches!(progress.get(), PairingProgress::Paired(_))>
                <p role="status" class="connection-heading" data-testid="pairing-complete">
                    {move || match progress.get() {
                        PairingProgress::Paired(label) => format!("{label} is paired"),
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
                                "This code is no longer available. Create another to pair a device."
                            </p>
                        </Show>
                    }
                }
            >
                <p class="connection-address">{address.clone()}</p>
                <p class="connection-pairing-digits" data-testid="pairing-digits">
                    {code.clone()}
                </p>
                <p class="connection-description">
                    "Open the address above and enter the code, or scan this QR with your phone camera."
                </p>
                {svg
                    .clone()
                    .map(|svg| {
                        view! {
                            <div
                                class="connection-qr"
                                role="img"
                                aria-label="Phone pairing QR code"
                                inner_html=svg
                            ></div>
                        }
                    })}
                <p class="connection-description">
                    {move || {
                        format!("Expires in {}:{:02}", remaining.get() / 60, remaining.get() % 60)
                    }}
                </p>
                <Show when=move || progress.get() == PairingProgress::Disconnected>
                    <p role="status" class="connection-description">
                        "Reconnecting to check pairing..."
                    </p>
                </Show>
                <p class="connection-address" data-testid="pairing-url">
                    {grant.url.clone()}
                </p>
            </Show>
        </div>
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "Unix seconds from the browser clock fit i64"
)]
fn now_seconds() -> i64 {
    (js_sys::Date::now() / 1000.0) as i64
}

#[derive(Clone, PartialEq, Eq)]
enum PairingProgress {
    Waiting,
    Paired(String),
    Expired,
    Unavailable,
    Disconnected,
}

async fn watch_pairing(
    client: MimuxClient,
    credential: String,
    expires_at: i64,
    progress: RwSignal<PairingProgress>,
    on_paired: Callback<()>,
) {
    let remaining_ms =
        u32::try_from(expires_at.saturating_sub(now_seconds()).clamp(0, 900) * 1000).unwrap_or(0);
    let operation = async {
        loop {
            let response = crate::shared::streaming::Updates::open(
                client.clone(),
                pb::stream_open::Request::Pairing(pb::WatchPairingRequest {
                    credential: credential.clone(),
                }),
            )
            .await;
            if let Ok(response) = response
                && consume_pairing(response, progress, on_paired).await
            {
                return;
            }
            progress.set(PairingProgress::Disconnected);
            gloo_timers::future::TimeoutFuture::new(2000).await;
        }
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

fn subscribe_pairing(
    credential: String,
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
                watch_pairing(client, credential, expires_at, progress, on_paired),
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
        let next = match update.state {
            Some(pb::watch_pairing_response::State::ExpiresAtUnixSeconds(_)) => {
                PairingProgress::Waiting
            }
            Some(pb::watch_pairing_response::State::Paired(device)) => {
                PairingProgress::Paired(device.label)
            }
            Some(pb::watch_pairing_response::State::Expired(true)) => PairingProgress::Expired,
            Some(pb::watch_pairing_response::State::Unavailable(true)) => {
                PairingProgress::Unavailable
            }
            _ => break,
        };
        let paired = matches!(next, PairingProgress::Paired(_));
        let terminal = next != PairingProgress::Waiting;
        progress.set(next);
        if paired {
            on_paired.run(());
        }
        if terminal {
            return true;
        }
    }
    false
}
