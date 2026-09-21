use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;
use mimux_models::{
    Profile, ProfileId,
    terminal_layout::{ProjectTerminalLayout, TerminalLayoutId},
};

use crate::{
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            button::{Button, ButtonSize, ButtonVariant},
            note::Note,
        },
    },
    views::{
        profiles::api::update_profile_terminal_layout::{
            UpdateProfileTerminalLayout, use_update_profile_terminal_layout,
        },
        terminal::terminal_layouts::layout_selector::TerminalLayoutField,
    },
};

#[derive(Clone, Copy)]
pub(super) struct ProfileTerminalLayoutState {
    saved: RwSignal<Option<TerminalLayoutId>>,
    value: RwSignal<ProjectTerminalLayout>,
}

impl ProfileTerminalLayoutState {
    pub(super) fn dirty(self) -> bool {
        self.value.get().selection() != self.saved.get()
    }

    pub(super) fn discard(self) {
        self.value.set(
            self.saved
                .get_untracked()
                .map(ProjectTerminalLayout::selected)
                .unwrap_or_default(),
        );
    }

    pub(super) fn new() -> Self {
        Self {
            saved: RwSignal::new(None),
            value: RwSignal::new(ProjectTerminalLayout::default()),
        }
    }

    pub(super) fn reconcile(self, profile: &Profile) {
        if self.value.get_untracked().selection() == self.saved.get_untracked() {
            self.saved.set(profile.terminal_layout());
            self.value.set(
                profile
                    .terminal_layout()
                    .map(ProjectTerminalLayout::selected)
                    .unwrap_or_default(),
            );
        }
    }
}

#[component]
pub(super) fn ProfileTerminalLayout(
    profile_id: ProfileId,
    state: ProfileTerminalLayoutState,
) -> impl IntoView {
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let ProfileTerminalLayoutState { saved, value } = state;
    let dirty = Signal::derive(move || state.dirty());
    let update = use_update_profile_terminal_layout(move |selection, result| match result {
        Ok(()) => {
            saved.set(selection);
            toasts.success(t_string!(i18n, workspace.layout_saved));
        }
        Err(error) => toasts.error(report_request_error(
            "saving profile layout failed",
            i18n.get_locale_untracked(),
            &error,
            |locale, _| td_string!(locale, workspace.layout_failed).to_owned(),
        )),
    });
    view! {
        <TerminalLayoutField value label=t_string!(i18n, workspace.layout).to_owned() />
        <Note>{t_string!(i18n, workspace.profile_hint)}</Note>
        <Button
            size=ButtonSize::Compact
            variant=ButtonVariant::AccentSubtle
            disabled=Signal::derive(move || !dirty.get() || update.pending().get())
            on_click=Callback::new(move |()| {
                update
                    .dispatch_local(UpdateProfileTerminalLayout {
                        profile: profile_id,
                        layout: value.get_untracked().selection(),
                        observed: saved.get_untracked(),
                    });
            })
        >
            {t_string!(i18n, common.save)}
        </Button>
    }
}
