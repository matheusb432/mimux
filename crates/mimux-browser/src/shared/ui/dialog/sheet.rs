use biji_ui::components::drawer;
use leptos::{portal::Portal, prelude::*};

use super::root::{DIALOG_HIDE_CLASS, DIALOG_SCRIM_CLASS, DIALOG_SHOW_CLASS, DialogCloseButton};

/// Selects the viewport placement used by [`DialogSheet`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DialogSheetPresentation {
    /// Floats above the screen edges and safe areas.
    Floating,
    /// Docks above the current software-keyboard boundary.
    KeyboardDocked,
}

impl DialogSheetPresentation {
    #[inline]
    const fn surface_class(self) -> &'static str {
        match self {
            Self::Floating => "ui-dialog-sheet-surface ui-dialog-sheet-surface-floating",
            Self::KeyboardDocked => {
                "ui-dialog-sheet-surface ui-dialog-sheet-surface-keyboard-docked"
            }
        }
    }
}

/// Renders a titled sheet with either floating or keyboard-docked placement.
#[component]
pub fn DialogSheet(
    #[prop(into)] title: String,
    #[prop(into)] description: String,
    presentation: DialogSheetPresentation,
    #[prop(into)] close_label: String,
    children: ChildrenFn,
) -> impl IntoView {
    let close_label = StoredValue::new(close_label);
    let title = StoredValue::new(title);
    let description = StoredValue::new(description);
    let floating = presentation == DialogSheetPresentation::Floating;
    let keyboard_docked = presentation == DialogSheetPresentation::KeyboardDocked;
    view! {
        <Portal>
            {
                let children = children.clone();
                view! {
                    <DialogSheetOverlay {..} class:bottom-software-keyboard-inset=keyboard_docked />
                    <div
                        class="ui-dialog-sheet-viewport"
                        class:ui-dialog-sheet-viewport-floating=floating
                        class:ui-dialog-sheet-viewport-keyboard-docked=keyboard_docked
                    >
                        <DialogSheetSurface class=presentation.surface_class()>
                            <div
                                class:ui-dialog-sheet-header-floating=floating
                                class:contents=keyboard_docked
                            >
                                <drawer::Title
                                    class=""
                                    {..}
                                    class:ui-dialog-sheet-title-floating=floating
                                    class:sr-only=keyboard_docked
                                >
                                    {title.get_value()}
                                </drawer::Title>
                                <drawer::Description
                                    class=""
                                    {..}
                                    class:ui-dialog-sheet-description-floating=floating
                                    class:sr-only=keyboard_docked
                                >
                                    {description.get_value()}
                                </drawer::Description>
                            </div>
                            <div class="absolute right-4 top-3">
                                <DialogCloseButton label=close_label.get_value() />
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
        <drawer::Content class=class show_class=DIALOG_SHOW_CLASS hide_class=DIALOG_HIDE_CLASS>
            {children()}
        </drawer::Content>
    }
}
