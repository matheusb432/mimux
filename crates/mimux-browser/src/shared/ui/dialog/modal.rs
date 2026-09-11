use biji_ui::components::drawer;
use leptos::{portal::Portal, prelude::*};

use super::root::{DIALOG_HIDE_CLASS, DIALOG_SCRIM_CLASS, DIALOG_SHOW_CLASS, DialogCloseButton};

pub(super) const DIALOG_MODAL_VIEWPORT_CLASS: &str = "ui-dialog-modal-viewport";
pub(super) const DIALOG_MODAL_SURFACE_CLASS: &str = "ui-dialog-modal-surface";
pub(super) const DIALOG_MODAL_SURFACE_EXPANDED_CLASS: &str =
    "ui-dialog-modal-surface ui-dialog-modal-surface-expanded";
pub(super) const DIALOG_TITLE_CLASS: &str = "ui-dialog-title";
pub(super) const DIALOG_DESCRIPTION_CLASS: &str = "ui-dialog-description";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum DialogModalSize {
    #[default]
    Compact,
    Expanded,
}

impl DialogModalSize {
    #[inline]
    const fn surface_class(self) -> &'static str {
        match self {
            Self::Compact => DIALOG_MODAL_SURFACE_CLASS,
            Self::Expanded => DIALOG_MODAL_SURFACE_EXPANDED_CLASS,
        }
    }
}

/// Renders a titled modal surface inside the current dialog portal.
///
/// Content controls precede the header close action in DOM order to preserve initial form focus.
#[component]
pub fn DialogModal(
    #[prop(into)] title: String,
    #[prop(into)] description: String,
    #[prop(optional)] size: DialogModalSize,
    #[prop(optional, into)] close_label: Option<String>,
    children: ChildrenFn,
) -> impl IntoView {
    let title = StoredValue::new(title);
    let description = StoredValue::new(description);
    let close_label = StoredValue::new(close_label);
    view! {
        <Portal>
            {
                let children = children.clone();
                view! {
                    <drawer::Overlay
                        class=DIALOG_SCRIM_CLASS
                        show_class=DIALOG_SHOW_CLASS
                        hide_class=DIALOG_HIDE_CLASS
                    />
                    <div class=DIALOG_MODAL_VIEWPORT_CLASS>
                        <drawer::Content
                            class=size.surface_class()
                            show_class=DIALOG_SHOW_CLASS
                            hide_class=DIALOG_HIDE_CLASS
                        >
                            <div
                                class="flex shrink-0 items-start gap-3"
                                class:pr-14=close_label.with_value(Option::is_some)
                                class:min-h-touch-target=close_label.with_value(Option::is_some)
                            >
                                <drawer::Title class=format!(
                                    "{DIALOG_TITLE_CLASS} min-w-0 flex-1",
                                )>{title.get_value()}</drawer::Title>

                            </div>
                            <drawer::Description class=DIALOG_DESCRIPTION_CLASS>
                                {description.get_value()}
                            </drawer::Description>
                            {children()}
                            {close_label
                                .get_value()
                                .map(|label| {
                                    view! {
                                        <div class="absolute right-4 top-4">
                                            <DialogCloseButton label />
                                        </div>
                                    }
                                })}
                        </drawer::Content>
                    </div>
                }
            }
        </Portal>
    }
}
