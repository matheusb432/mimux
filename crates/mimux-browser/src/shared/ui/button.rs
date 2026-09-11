use leptos::{html, prelude::*};

/// Selects the semantic emphasis of a [`Button`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    /// Emphasizes the primary action on a surface.
    #[default]
    Primary,
    /// Presents a neutral action with a bordered background.
    Secondary,
    /// Emphasizes a destructive or irreversible action.
    Danger,
    /// Presents a low-emphasis action without a visible border.
    Ghost,
    /// Presents a low-emphasis action using the accent color.
    AccentSubtle,
}

impl ButtonVariant {
    #[inline]
    const fn as_str(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Secondary => "secondary",
            Self::Danger => "danger",
            Self::Ghost => "ghost",
            Self::AccentSubtle => "accent-subtle",
        }
    }
}

/// Selects the spacing and typography of a [`Button`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ButtonSize {
    /// Uses the standard dialog and form-action presentation.
    #[default]
    Standard,
    /// Uses compact typography while retaining the minimum touch target.
    Compact,
}

impl ButtonSize {
    #[inline]
    const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Compact => "compact",
        }
    }
}

/// Selects the native form behavior of a [`Button`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ButtonType {
    /// Does not submit or reset an enclosing form.
    #[default]
    Button,
    /// Submits the enclosing form through its native submit event.
    #[allow(
        dead_code,
        reason = "the component preview exercises submission before the project form ships"
    )]
    Submit,
}

impl ButtonType {
    pub(super) const fn as_html_type(self) -> &'static str {
        match self {
            Self::Button => "button",
            Self::Submit => "submit",
        }
    }
}

/// Renders a semantic text action with shared focus, disabled, and loading behavior.
///
/// Loading disables activation and exposes `aria-busy`. Pass icons and text as children so the
/// component can keep their spacing consistent. The default [`ButtonType`] does not participate in
/// form submission; select [`ButtonType::Submit`] to dispatch the enclosing form's submit event.
#[component]
pub fn Button(
    children: Children,
    #[prop(optional)] on_click: Option<Callback<()>>,
    #[prop(optional)] button_type: ButtonType,
    #[prop(optional)] variant: ButtonVariant,
    #[prop(optional)] size: ButtonSize,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] aria_pressed: Option<Signal<bool>>,
    #[prop(optional, into)] aria_controls: Option<String>,
    #[prop(optional)] aria_expanded: Option<Signal<bool>>,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional)] node_ref: NodeRef<html::Button>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] loading: Signal<bool>,
) -> impl IntoView {
    view! {
        <button
            class="ui-button"
            data-variant=variant.as_str()
            data-size=size.as_str()
            node_ref=node_ref
            type=button_type.as_html_type()
            data-testid=test_id
            aria-label=aria_label
            aria-controls=aria_controls
            aria-expanded=move || aria_expanded.map(|expanded| expanded.get().to_string())
            aria-pressed=move || aria_pressed.map(|pressed| pressed.get().to_string())
            aria-busy=move || loading.get().to_string()
            aria-disabled=move || (disabled.get() || loading.get()).to_string()
            prop:disabled=move || disabled.get() || loading.get()
            on:click=move |_| {
                if let Some(on_click) = on_click.as_ref() {
                    on_click.run(());
                }
            }
        >
            <span
                class="ui-button-spinner"
                class:hidden=move || !loading.get()
                aria-hidden="true"
            ></span>
            {children()}
        </button>
    }
}
