use std::time::Duration;

use leptos::{
    html,
    leptos_dom::helpers::{TimeoutHandle, set_timeout_with_handle},
    portal::Portal,
    prelude::*,
};

use super::{
    notifications::{DialogNotificationLayer, DialogNotifications},
    root::use_dialog_control,
};
use crate::shared::error::{log_error, opaque_diagnostic};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum DialogPresentation {
    #[default]
    Backdrop,
    Compact,
    Expanded,
    Sheet,
    KeyboardDocked,
    Confirmation,
    BottomShelf,
}

impl DialogPresentation {
    const fn value(self) -> &'static str {
        match self {
            Self::Backdrop => "backdrop",
            Self::Compact => "compact",
            Self::Expanded => "expanded",
            Self::Sheet => "sheet",
            Self::KeyboardDocked => "keyboard-docked",
            Self::Confirmation => "confirmation",
            Self::BottomShelf => "bottom-shelf",
        }
    }
}

#[component]
pub fn DialogBackdrop(
    #[prop(into)] aria_label: Signal<String>,
    #[prop(optional)] presentation: DialogPresentation,
    #[prop(optional, into)] close_disabled: Signal<bool>,
    #[prop(optional_no_strip)] on_dismiss: Option<Callback<()>>,
    #[prop(optional_no_strip)] on_close: Option<Callback<()>>,
    #[prop(optional_no_strip)] labelled_by: Option<String>,
    #[prop(optional_no_strip)] described_by: Option<String>,
    children: ChildrenFn,
) -> impl IntoView {
    let control = use_dialog_control();
    let notifications = use_context::<DialogNotifications>()
        .map(|notifications| (notifications, notifications.allocate()));
    let presence = use_dialog_presence(control, notifications, on_close);
    let element = presence.element;
    let dismiss = Callback::new(move |()| {
        if !close_disabled.get_untracked() {
            if let Some(on_dismiss) = on_dismiss {
                on_dismiss.run(());
            } else {
                control.close();
            }
        }
    });
    let backdrop_pressed = RwSignal::new(false);
    view! {
        <Portal>
            <dialog
                node_ref=element
                id=control.id.get_value()
                class="ui-dialog"
                data-presentation=presentation.value()
                data-state=move || presence.phase.get().value()
                role=if presentation == DialogPresentation::Confirmation {
                    "alertdialog"
                } else {
                    "dialog"
                }
                aria-modal="true"
                aria-hidden=move || (presence.phase.get() == DialogPhase::Closed).then_some("true")
                aria-label=move || aria_label.get()
                aria-labelledby=labelled_by.clone()
                aria-describedby=described_by.clone()
                on:cancel=move |event: web_sys::Event| {
                    event.prevent_default();
                    dismiss.run(());
                }
                on:close=move |_| {
                    if element.get().is_some_and(|element| !element.open()) {
                        control.close();
                    }
                }
                on:pointerdown=move |event| {
                    backdrop_pressed.set(event.target() == event.current_target());
                }
                on:click=move |event| {
                    if presentation != DialogPresentation::Confirmation
                        && backdrop_pressed.get_untracked()
                        && event.target() == event.current_target()
                    {
                        dismiss.run(());
                    }
                }
            >
                {children()}
                <DialogNotificationLayer notifications />
            </dialog>
        </Portal>
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DialogPhase {
    Closed,
    Open,
    Closing,
}

impl DialogPhase {
    const fn value(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Open => "open",
            Self::Closing => "closing",
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("the browser rejected showing the dialog")]
struct DialogShowError(#[source] anyhow::Error);

#[derive(Clone, Copy)]
struct DialogPresence {
    element: NodeRef<html::Dialog>,
    phase: RwSignal<DialogPhase>,
}

fn use_dialog_presence(
    control: super::root::DialogControl,
    notifications: Option<(DialogNotifications, usize)>,
    on_close: Option<Callback<()>>,
) -> DialogPresence {
    let presence = DialogPresence {
        element: NodeRef::new(),
        phase: RwSignal::new(DialogPhase::Closed),
    };
    let timeout = StoredValue::new(None::<TimeoutHandle>);
    Effect::new(move |_| {
        let open = control.is_open();
        let Some(element) = presence.element.get() else {
            return;
        };
        if let Some(timeout) = timeout.get_value() {
            timeout.clear();
        }
        timeout.set_value(None);
        let opening = open && !element.open();
        if opening && let Err(error) = element.show_modal() {
            log_error(
                "showing dialog failed",
                DialogShowError(opaque_diagnostic(&error)),
            );
            control.close();
            if let Some(on_close) = on_close {
                on_close.run(());
            }
            return;
        }
        if opening && let Some((notifications, id)) = notifications {
            notifications.activate(id);
        }
        if open {
            presence.phase.set(DialogPhase::Open);
            return;
        }
        if !element.open() {
            return;
        }
        presence.phase.set(DialogPhase::Closing);
        let finish = move || {
            element.close();
            presence.phase.set(DialogPhase::Closed);
            timeout.set_value(None);
            if let Some((notifications, id)) = notifications {
                notifications.deactivate(id);
            }
            control.restore_focus();
            if let Some(on_close) = on_close {
                on_close.run(());
            }
        };
        if super::super::reduced_motion::prefers_reduced_motion() {
            finish();
        } else {
            match set_timeout_with_handle(finish.clone(), Duration::from_millis(120)) {
                Ok(handle) => timeout.set_value(Some(handle)),
                Err(_) => finish(),
            }
        }
    });
    on_cleanup(move || {
        if let Some(timeout) = timeout.get_value() {
            timeout.clear();
        }
        if let Some((notifications, id)) = notifications {
            notifications.deactivate(id);
        }
    });
    presence
}
