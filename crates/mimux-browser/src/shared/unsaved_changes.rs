use leptos::prelude::*;
use leptos_i18n::td_string;
use mimux_i18n::use_i18n;
use send_wrapper::SendWrapper;
use wasm_bindgen::JsCast;

use super::ui::{
    dialog::{ConfirmationDialog, ConfirmationDialogContent, DialogActions},
    icon_button::{IconButton, IconButtonTone, IconButtonVariant},
    lucide_icon::LucideIcon,
};

mod navigation;
pub(crate) use navigation::{use_guarded_navigate, use_switching_navigate};

#[derive(Clone, Copy)]
pub(crate) struct UnsavedChanges {
    drafts: RwSignal<Vec<Memo<bool>>>,
    pending: StoredValue<Option<Callback<()>>>,
    open: RwSignal<bool>,
    focus_return: StoredValue<Option<SendWrapper<web_sys::HtmlElement>>>,
}

impl UnsavedChanges {
    pub(crate) fn expect() -> Self {
        expect_context()
    }

    pub(crate) fn is_dirty(self) -> bool {
        self.drafts
            .with(|drafts| drafts.iter().any(|draft| draft.try_get().unwrap_or(false)))
    }

    fn restore_focus(self) {
        let Some(element) = self.focus_return.get_value() else {
            return;
        };
        request_animation_frame(move || {
            if element.is_connected() {
                let _ = element.focus();
            }
        });
    }

    pub(crate) fn confirm_if(self, dirty: bool, action: Callback<()>) {
        if !dirty {
            self.pending.set_value(None);
            self.open.set(false);
            action.run(());
            return;
        }
        if self.open.get_untracked() {
            return;
        }
        self.focus_return.set_value(
            web_sys::window()
                .and_then(|window| window.document())
                .and_then(|document| document.active_element())
                .and_then(|element| element.dyn_into().ok())
                .map(SendWrapper::new),
        );
        self.pending.set_value(Some(action));
        self.open.set(true);
    }
}

pub(crate) fn use_unsaved_changes(dirty: impl Fn() -> bool + Send + Sync + 'static) {
    let Some(guard) = use_context::<UnsavedChanges>() else {
        return;
    };
    let draft = Memo::new(move |_| dirty());
    guard.drafts.update(|drafts| drafts.push(draft));
    on_cleanup(move || {
        guard
            .drafts
            .try_update(|drafts| drafts.retain(|entry| *entry != draft));
    });
}

pub(crate) fn provide_unsaved_changes() {
    let guard = UnsavedChanges {
        drafts: RwSignal::new(Vec::new()),
        pending: StoredValue::new(None),
        open: RwSignal::new(false),
        focus_return: StoredValue::new(None),
    };
    provide_context(guard);
    navigation::provide_navigation_history(guard);
    Effect::new(move |_| {
        if !guard.is_dirty() {
            guard.pending.set_value(None);
            guard.open.set(false);
            return;
        }
        let listener = window_event_listener(leptos::ev::beforeunload, move |event| {
            if untrack(move || guard.is_dirty()) {
                event.prevent_default();
                event.set_return_value("true");
            }
        });
        on_cleanup(move || listener.remove());
    });
}

#[component]
pub(crate) fn UnsavedChangesDialog() -> impl IntoView {
    let i18n = use_i18n();
    let guard = UnsavedChanges::expect();
    Effect::new(move |previous| {
        let open = guard.open.get();
        if previous == Some(true) && !open {
            guard.pending.set_value(None);
            guard.restore_focus();
        }
        open
    });
    move || {
        let locale = i18n.get_locale();
        view! {
            <ConfirmationDialog open=guard.open trigger_test_id="unsaved-changes-trigger">
                <ConfirmationDialogContent
                    title=td_string!(locale, unsaved_changes.title)
                    description=td_string!(locale, unsaved_changes.description)
                    close_label=td_string!(locale, unsaved_changes.keep_editing)
                >
                    <DialogActions slot:actions>
                        <IconButton
                            variant=IconButtonVariant::Primary
                            tone=IconButtonTone::Danger
                            aria_label=td_string!(locale, unsaved_changes.discard)
                            on_click=Callback::new(move |()| {
                                let action = guard.pending.get_value();
                                guard.pending.set_value(None);
                                guard.open.set(false);
                                if let Some(action) = action {
                                    action.try_run(());
                                }
                            })
                        >
                            <LucideIcon icon=icondata::LuUndo2 size=24 />
                        </IconButton>
                    </DialogActions>
                </ConfirmationDialogContent>
            </ConfirmationDialog>
        }
    }
}
