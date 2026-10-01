//! Copying a file path to the clipboard.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};

use crate::shared::{
    clipboard::{self, ClipboardError},
    error::log_error,
    toast::toast_context::ToastContext,
    ui::{
        button::{Button, ButtonSize, ButtonVariant},
        lucide_icon::LucideIcon,
    },
};

#[component]
pub(super) fn CopyPathButton(path: String) -> impl IntoView {
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let pending = RwSignal::new(false);
    let copy = Callback::new(move |()| {
        let copy = clipboard::copy_text(&path);
        pending.set(true);
        spawn_local(async move {
            let result = copy.await;
            if pending.try_set(false).is_some() {
                return;
            }
            report_path_copy(result, toasts, i18n.get_locale_untracked());
        });
    });
    view! {
        <Button
            variant=ButtonVariant::Secondary
            size=ButtonSize::Compact
            on_click=copy
            loading=pending
        >
            <LucideIcon icon=icondata::LuCopy size=16 />
            {move || t_string!(i18n, files.copy_path)}
        </Button>
    }
}

pub(crate) fn report_path_copy(
    result: Result<(), ClipboardError>,
    toasts: ToastContext,
    locale: Locale,
) {
    match result {
        Ok(()) => toasts.success(td_string!(locale, files.path_copied)),
        Err(error) => {
            log_error("copying a file path failed", error);
            toasts.error(td_string!(locale, files.path_copy_failed));
        }
    }
}
