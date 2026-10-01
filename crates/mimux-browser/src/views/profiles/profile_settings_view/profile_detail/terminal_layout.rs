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
            icon_button::{IconButton, IconButtonVariant},
            lucide_icon::LucideIcon,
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
    save: Action<UpdateProfileTerminalLayout, ()>,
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
        let saved = RwSignal::new(None);
        let i18n = use_i18n();
        let toasts = expect_context::<ToastContext>();
        let save = use_update_profile_terminal_layout(move |selection, result| match result {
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
        Self {
            saved,
            value: RwSignal::new(ProjectTerminalLayout::default()),
            save,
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
pub(super) fn ProfileTerminalLayout(state: ProfileTerminalLayoutState) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <TerminalLayoutField value=state.value label=t_string!(i18n, workspace.layout).to_owned() />
        <Note>{t_string!(i18n, workspace.profile_hint)}</Note>
    }
}

#[component]
pub(super) fn ProfileTerminalLayoutSave(
    profile_id: ProfileId,
    state: ProfileTerminalLayoutState,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <IconButton
            variant=IconButtonVariant::Primary
            aria_label=t_string!(i18n, common.save)
            disabled=Signal::derive(move || !state.dirty())
            aria_busy=state.save.pending()
            on_click=Callback::new(move |()| {
                state
                    .save
                    .dispatch_local(UpdateProfileTerminalLayout {
                        profile: profile_id,
                        layout: state.value.get_untracked().selection(),
                        observed: state.saved.get_untracked(),
                    });
            })
        >
            <LucideIcon icon=icondata::LuSave size=18 />
        </IconButton>
    }
}
