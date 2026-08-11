use biji_ui::{cn, components::drawer};
use leptos::{portal::Portal, prelude::*};

use super::root::{DIALOG_HIDE_CLASS, DIALOG_SCRIM_CLASS, DIALOG_SHOW_CLASS};

/// Selects the viewport placement used by [`DialogSheet`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DialogSheetPresentation {
    /// Floats above the screen edges and safe areas.
    Floating,
    /// Docks above the current software-keyboard boundary.
    KeyboardDocked,
}

/// Renders a titled sheet with either floating or keyboard-docked placement.
#[component]
pub fn DialogSheet(
    #[prop(into)] title: String,
    #[prop(into)] description: String,
    presentation: DialogSheetPresentation,
    children: ChildrenFn,
) -> impl IntoView {
    let title = StoredValue::new(title);
    let description = StoredValue::new(description);
    let floating = presentation == DialogSheetPresentation::Floating;
    let keyboard_docked = presentation == DialogSheetPresentation::KeyboardDocked;
    let surface_class = match presentation {
        DialogSheetPresentation::Floating => {
            "relative mx-auto max-h-full max-w-md rounded-3xl border bg-bg"
        }
        DialogSheetPresentation::KeyboardDocked => {
            "max-h-[70dvh] rounded-t-2xl border-t bg-surface px-3 pb-[calc(12px+var(--spacing-visible-safe-area-bottom))] pt-3"
        }
    };

    view! {
        <Portal>
            {
                let children = children.clone();
                view! {
                    <DialogSheetOverlay
                        {..}
                        class=("bottom-[var(--software-keyboard-inset-height)]", keyboard_docked)
                    />
                    <div
                        class="pointer-events-none fixed inset-x-0 z-(--z-dialog-surface) flex items-end"
                        class=("top-[calc(12px+var(--spacing-safe-area-top))]", floating)
                        class=("bottom-[calc(12px+var(--spacing-safe-area-bottom))]", floating)
                        class:px-3=floating
                        class:top-0=keyboard_docked
                        class=("bottom-[var(--software-keyboard-inset-height)]", keyboard_docked)
                    >
                        <DialogSheetSurface class=surface_class>
                            <div
                                class:border-b=floating
                                class:border-line=floating
                                class:px-4=floating
                                class:pb-3=floating
                                class:pt-4=floating
                                class:pr-28=floating
                                class:contents=keyboard_docked
                            >
                                <drawer::Title
                                    class=""
                                    {..}
                                    class:text-lg=floating
                                    class:font-bold=floating
                                    class=("tracking-[-0.02em]", floating)
                                    class:sr-only=keyboard_docked
                                >
                                    {title.get_value()}
                                </drawer::Title>
                                <drawer::Description
                                    class=""
                                    {..}
                                    class:mt-1=floating
                                    class:text-xs=floating
                                    class:leading-relaxed=floating
                                    class:text-faint=floating
                                    class:sr-only=keyboard_docked
                                >
                                    {description.get_value()}
                                </drawer::Description>
                            </div>
                            {children()}
                        </DialogSheetSurface>
                    </div>
                }
            }
        </Portal>
    }
}

#[component]
fn DialogSheetOverlay() -> impl IntoView {
    view! {
        <drawer::Overlay
            class=DIALOG_SCRIM_CLASS
            show_class=DIALOG_SHOW_CLASS
            hide_class=DIALOG_HIDE_CLASS
        />
    }
}

#[component]
fn DialogSheetSurface(#[prop(into)] class: String, children: ChildrenFn) -> impl IntoView {
    let children = children.clone();

    view! {
        <drawer::Content
            class=cn!(
                "flex w-full origin-bottom flex-col overflow-hidden border-line shadow-dialog-sheet motion-safe:animate-entry-scale",
                class
            )
            show_class=DIALOG_SHOW_CLASS
            hide_class=DIALOG_HIDE_CLASS
        >
            {children()}
        </drawer::Content>
    }
}
