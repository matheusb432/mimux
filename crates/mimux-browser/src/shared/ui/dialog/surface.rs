use leptos::prelude::*;

use super::{
    super::{
        app_bar::AppBar, icon_button::IconButton, lucide_icon::LucideIcon,
        page_title::PageTitleHelp,
    },
    DialogModalHeader,
    actions::DialogActions,
    backdrop::{DialogBackdrop, DialogPresentation},
    root::use_dialog_control,
};

#[component]
pub(super) fn DialogSurface(
    title: Signal<String>,
    description: String,
    close_label: String,
    presentation: DialogPresentation,
    #[prop(optional)] header: DialogModalHeader,
    close_disabled: Signal<bool>,
    #[prop(optional_no_strip)] title_help: Option<PageTitleHelp>,
    #[prop(optional_no_strip)] on_dismiss: Option<Callback<()>>,
    #[prop(optional_no_strip)] on_close: Option<Callback<()>>,
    #[prop(optional_no_strip)] title_icon: Option<ViewFn>,
    #[prop(optional_no_strip)] actions: Option<DialogActions>,
    children: ChildrenFn,
) -> impl IntoView {
    let control = use_dialog_control();
    let title_id = format!("{}-title", control.id.get_value());
    let description_id = format!("{}-description", control.id.get_value());
    let has_description = !description.is_empty();
    let description = StoredValue::new(description);
    let close_label = StoredValue::new(close_label);
    let title_icon = StoredValue::new(title_icon);
    let actions = StoredValue::new(actions);
    let dismiss = on_dismiss.unwrap_or_else(|| Callback::new(move |()| control.close()));
    let request_dismiss = Callback::new(move |()| {
        if !close_disabled.get_untracked() {
            dismiss.run(());
        }
    });
    view! {
        <DialogBackdrop
            aria_label=title
            presentation
            close_disabled
            on_dismiss=Some(request_dismiss)
            on_close
            labelled_by=(header == DialogModalHeader::Dialog).then_some(title_id.clone())
            described_by=has_description.then_some(description_id.clone())
        >
            <section class="ui-dialog-surface">
                {if header == DialogModalHeader::Page {
                    if let Some(title_help) = title_help {
                        view! {
                            <AppBar
                                title
                                title_help
                                back_label=close_label.get_value()
                                back_disabled=close_disabled
                                on_back=request_dismiss
                                without_status=true
                            />
                        }
                            .into_any()
                    } else {
                        view! {
                            <AppBar
                                title
                                back_label=close_label.get_value()
                                back_disabled=close_disabled
                                on_back=request_dismiss
                                without_status=true
                            />
                        }
                            .into_any()
                    }
                } else {
                    view! {
                        <header class="ui-dialog-header">
                            {title_icon.get_value().map(|icon| icon.run())}
                            <h2 id=title_id.clone() class="ui-dialog-title">
                                {move || title.get()}
                            </h2>
                            <IconButton
                                aria_label=close_label.get_value()
                                disabled=close_disabled
                                on_click=request_dismiss
                            >
                                <LucideIcon icon=icondata::LuX size=20 />
                            </IconButton>
                        </header>
                    }
                        .into_any()
                }}
                <div class="ui-dialog-body">
                    {has_description
                        .then(|| {
                            view! {
                                <p id=description_id.clone() class="ui-dialog-description">
                                    {description.get_value()}
                                </p>
                            }
                        })} {children()}
                </div>
                {actions
                    .with_value(|actions| {
                        actions
                            .as_ref()
                            .map(|actions| {
                                view! {
                                    <footer class="ui-dialog-actions">
                                        {(actions.children)()}
                                    </footer>
                                }
                            })
                    })}
            </section>
        </DialogBackdrop>
    }
}
