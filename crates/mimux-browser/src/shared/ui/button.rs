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

/// Selects the spacing and typography of a [`Button`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ButtonSize {
    /// Uses the standard dialog and form-action presentation.
    #[default]
    Standard,
    /// Uses compact typography while retaining the minimum touch target.
    Compact,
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
    let behavior = ButtonBehavior {
        on_click,
        button_type,
        aria_label,
        aria_pressed,
        aria_controls,
        aria_expanded,
        test_id,
        node_ref,
        disabled,
        loading,
    };

    view! {
        <ButtonColorAttributes variant size behavior>
            {children()}
        </ButtonColorAttributes>
    }
}

#[component]
fn ButtonColorAttributes(
    children: Children,
    variant: ButtonVariant,
    size: ButtonSize,
    behavior: ButtonBehavior,
) -> impl IntoView {
    let primary = variant == ButtonVariant::Primary;
    let secondary = variant == ButtonVariant::Secondary;
    let danger = variant == ButtonVariant::Danger;
    let ghost = variant == ButtonVariant::Ghost;
    let accent_subtle = variant == ButtonVariant::AccentSubtle;

    view! {
        <ButtonInteractionAttributes
            variant
            size
            behavior
            {..}
            class:border-accent=primary
            class:bg-accent=primary
            class:border-line=secondary
            class:bg-bg=secondary
            class:text-text=secondary
            class:border-danger=danger
            class:bg-danger=danger
            class:text-bg2=primary || danger
            class:border-transparent=ghost
            class:bg-transparent=ghost
            class:text-dim=ghost
            class=("border-accent/30", accent_subtle)
            class=("bg-accent/10", accent_subtle)
            class:text-accent=accent_subtle
        >
            {children()}
        </ButtonInteractionAttributes>
    }
}

#[component]
fn ButtonInteractionAttributes(
    children: Children,
    variant: ButtonVariant,
    size: ButtonSize,
    behavior: ButtonBehavior,
) -> impl IntoView {
    let primary = variant == ButtonVariant::Primary;
    let secondary = variant == ButtonVariant::Secondary;
    let danger = variant == ButtonVariant::Danger;
    let ghost = variant == ButtonVariant::Ghost;
    let accent_subtle = variant == ButtonVariant::AccentSubtle;

    view! {
        <ButtonSizeAttributes
            size
            behavior
            {..}
            class=("hover:bg-accent/90", primary)
            class=("disabled:hover:bg-accent", primary)
            class=("hover:bg-surface2", secondary)
            class=("disabled:hover:bg-bg", secondary)
            class=("hover:bg-danger/90", danger)
            class=("disabled:hover:bg-danger", danger)
            class=("hover:bg-surface", ghost)
            class=("hover:text-text", ghost)
            class=("disabled:hover:bg-transparent", ghost)
            class=("disabled:hover:text-dim", ghost)
            class=("hover:bg-accent/20", accent_subtle)
            class=("disabled:hover:bg-accent/10", accent_subtle)
            class=("focus-visible:ring-danger", danger)
            class=("focus-visible:ring-accent", !danger)
        >
            {children()}
        </ButtonSizeAttributes>
    }
}

#[component]
fn ButtonSizeAttributes(
    children: Children,
    size: ButtonSize,
    behavior: ButtonBehavior,
) -> impl IntoView {
    let standard = size == ButtonSize::Standard;
    let compact = size == ButtonSize::Compact;

    view! {
        <ButtonElement
            behavior
            {..}
            class="inline-flex min-h-touch-target items-center justify-center gap-2 border font-semibold cursor-pointer motion-safe:transition-transform motion-safe:active:scale-95 focus:outline-none focus-visible:ring-2 disabled:cursor-default disabled:opacity-40"
            class:rounded-xl=standard
            class:px-4=standard
            class:py-2=standard
            class:text-sm=standard
            class:rounded-lg=compact
            class:px-3=compact
            class=("py-1.5", compact)
            class:text-xs=compact
        >
            {children()}
        </ButtonElement>
    }
}

struct ButtonBehavior {
    on_click: Option<Callback<()>>,
    button_type: ButtonType,
    aria_label: Option<String>,
    aria_pressed: Option<Signal<bool>>,
    aria_controls: Option<String>,
    aria_expanded: Option<Signal<bool>>,
    test_id: Option<String>,
    node_ref: NodeRef<html::Button>,
    disabled: Signal<bool>,
    loading: Signal<bool>,
}

#[component]
fn ButtonElement(children: Children, behavior: ButtonBehavior) -> impl IntoView {
    let ButtonBehavior {
        on_click,
        button_type,
        aria_label,
        aria_pressed,
        aria_controls,
        aria_expanded,
        test_id,
        node_ref,
        disabled,
        loading,
    } = behavior;
    let children = children();

    view! {
        <button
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
                class="h-4 w-4 shrink-0 rounded-full border-2 border-current border-r-transparent motion-safe:animate-spin motion-reduce:animate-none"
                class:hidden=move || !loading.get()
                aria-hidden="true"
            ></span>
            {children}
        </button>
    }
}
