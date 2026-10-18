use leptos::{html, prelude::*};
use leptos_i18n::t_string;
use leptos_router::hooks::use_location;
use mimux_i18n::use_i18n;
use mimux_wire::file_preview::FilePreviewRequest;
use wasm_bindgen_futures::JsFuture;

use super::files_view_state::FilesViewState;
use crate::{
    shared::{
        error::{log_error, opaque_diagnostic},
        foreground::{ForegroundContext, ForegroundEvent},
        toast::toast_context::ToastContext,
        ui::{file_system_browser::file_name, icon_button::IconButton, lucide_icon::LucideIcon},
    },
    views::connections::computers::ComputerSelection,
};

#[derive(Debug, thiserror::Error)]
#[error("the browser rejected audio playback")]
struct AudioPlaybackError(#[source] anyhow::Error);

pub(super) fn audio_content_type(path: &str) -> Option<&'static str> {
    match path.rsplit('.').next()?.to_ascii_lowercase().as_str() {
        "mp3" => Some("audio/mpeg"),
        "m4a" => Some("audio/mp4"),
        "aac" => Some("audio/aac"),
        "wav" => Some("audio/wav"),
        "flac" => Some("audio/flac"),
        "ogg" | "oga" => Some("audio/ogg"),
        "opus" => Some("audio/ogg; codecs=opus"),
        "weba" => Some("audio/webm"),
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct AudioPlayback {
    element: NodeRef<html::Audio>,
    path: RwSignal<Option<String>>,
    playing: RwSignal<bool>,
    pending: RwSignal<bool>,
    revision: RwSignal<u64>,
}

impl AudioPlayback {
    fn stop(self) {
        self.revision
            .update(|revision| *revision = revision.wrapping_add(1));
        if let Some(element) = self.element.get_untracked() {
            let _ = element.pause();
            let _ = element.remove_attribute("src");
            element.load();
        }
        self.path.set(None);
        self.playing.set(false);
        self.pending.set(false);
    }
}

#[component]
pub(super) fn AudioPlaybackProvider(children: Children) -> impl IntoView {
    let playback = AudioPlayback {
        element: NodeRef::new(),
        path: RwSignal::new(None),
        playing: RwSignal::new(false),
        pending: RwSignal::new(false),
        revision: RwSignal::new(0),
    };
    provide_context(playback);
    let files = expect_context::<FilesViewState>();
    let location = use_location();
    Effect::new(move |_| {
        location.pathname.track();
        location.search.track();
        files.listing_generation().track();
        files.query().track();
        files.search_mode();
        files.show_hidden_files();
        if files.viewing().get().is_some() || playback.path.get_untracked().is_some() {
            playback.stop();
        }
    });
    let foreground = expect_context::<ForegroundContext>();
    let subscription = send_wrapper::SendWrapper::new(foreground.subscribe(move |event| {
        if matches!(event, ForegroundEvent::Hidden) {
            playback.stop();
        }
    }));
    on_cleanup(move || {
        playback.stop();
        drop(subscription);
    });
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    view! {
        <audio
            node_ref=playback.element
            preload="none"
            crossorigin="use-credentials"
            on:playing=move |_| {
                playback.playing.set(true);
                playback.pending.set(false);
            }
            on:pause=move |_| {
                if playback.element.get_untracked().is_some_and(|element| element.paused()) {
                    playback.playing.set(false);
                    playback.pending.set(false);
                }
            }
            on:ended=move |_| {
                playback.playing.set(false);
                playback.pending.set(false);
            }
            on:error=move |_| {
                if playback.path.get_untracked().is_some() {
                    playback.stop();
                    toasts.error(t_string!(i18n, files.audio_failed));
                }
            }
        />
        {children()}
    }
}

#[component]
pub(super) fn AudioPlayButton(path: String, #[prop(optional)] disabled: bool) -> impl IntoView {
    let Some(content_type) = audio_content_type(&path) else {
        return ().into_any();
    };
    if !web_sys::HtmlAudioElement::new()
        .is_ok_and(|audio| !audio.can_play_type(content_type).is_empty())
    {
        return ().into_any();
    }
    let playback = expect_context::<AudioPlayback>();
    let computer = expect_context::<ComputerSelection>();
    let url = computer.url(&FilePreviewRequest { path: path.clone() }.url());
    let path = StoredValue::new(path);
    let active = Memo::new(move |_| {
        playback
            .path
            .with(|value| value.as_ref() == Some(&path.get_value()))
    });
    let playing = Signal::derive(move || active.get() && playback.playing.get());
    let pending = Signal::derive(move || active.get() && playback.pending.get());
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let name = file_name(&path.get_value());
    let view = view! {
        <IconButton
            disabled
            aria_busy=pending
            aria_label_signal=Signal::derive(move || {
                if playing.get() {
                    t_string!(i18n, files.audio_pause, name = name.as_str())
                } else {
                    t_string!(i18n, files.audio_play, name = name.as_str())
                }
            })
            on_click=Callback::new(move |()| {
                let Some(element) = playback.element.get_untracked() else { return };
                if active.get_untracked() && !element.paused() {
                    let _ = element.pause();
                    return;
                }
                playback.revision.update(|revision| *revision = revision.wrapping_add(1));
                let revision = playback.revision.get_untracked();
                if !active.get_untracked() {
                    element.set_src(&url);
                    playback.path.set(Some(path.get_value()));
                }
                playback.pending.set(true);
                let started = element.play();
                leptos::task::spawn_local(async move {
                    let result = match started {
                        Ok(started) => JsFuture::from(started).await.map(|_| ()),
                        Err(error) => Err(error),
                    };
                    if playback.revision.try_get_untracked() != Some(revision) {
                        return;
                    }
                    if let Err(error) = result {
                        log_error(
                            "playing file audio failed",
                            AudioPlaybackError(opaque_diagnostic(&error)),
                        );
                        playback.stop();
                        toasts.error(t_string!(i18n, files.audio_failed));
                    }
                });
            })
        >
            {move || {
                view! {
                    <LucideIcon
                        icon=if playing.get() { icondata::LuPause } else { icondata::LuPlay }
                        size=20
                    />
                }
            }}
        </IconButton>
    };
    view.into_any()
}
