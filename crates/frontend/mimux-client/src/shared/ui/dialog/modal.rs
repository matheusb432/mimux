use biji_ui::components::drawer;
use leptos::{portal::Portal, prelude::*};

use super::root::{DIALOG_HIDE_CLASS, DIALOG_SCRIM_CLASS, DIALOG_SHOW_CLASS};

pub(super) const DIALOG_MODAL_VIEWPORT_CLASS: &str =
    "pointer-events-none fixed inset-0 z-(--z-dialog-surface) flex items-center justify-center p-5";
pub(super) const DIALOG_MODAL_SURFACE_CLASS: &str = "w-full max-w-sm overflow-hidden rounded-2xl border border-line bg-surface p-4 shadow-dialog motion-safe:animate-entry-scale";
pub(super) const DIALOG_TITLE_CLASS: &str = "m-0 mb-1 text-base font-bold";
pub(super) const DIALOG_DESCRIPTION_CLASS: &str = "m-0 mb-4 text-sm text-dim";

/// Renders a titled modal surface inside the current dialog portal.
#[component]
pub fn DialogModal(
    #[prop(into)] title: String,
    #[prop(into)] description: String,
    children: ChildrenFn,
) -> impl IntoView {
    let title = StoredValue::new(title);
    let description = StoredValue::new(description);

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
                            class=DIALOG_MODAL_SURFACE_CLASS
                            show_class=DIALOG_SHOW_CLASS
                            hide_class=DIALOG_HIDE_CLASS
                        >
                            <drawer::Title class=DIALOG_TITLE_CLASS>
                                {title.get_value()}
                            </drawer::Title>
                            <drawer::Description class=DIALOG_DESCRIPTION_CLASS>
                                {description.get_value()}
                            </drawer::Description>
                            {children()}
                        </drawer::Content>
                    </div>
                }
            }
        </Portal>
    }
}
