use biji_ui::cn;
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

fn button_class(variant: ButtonVariant, size: ButtonSize) -> String {
    let size_class = match size {
        ButtonSize::Standard => "rounded-xl px-4 py-2 text-sm",
        ButtonSize::Compact => "rounded-lg px-3 py-1.5 text-xs",
    };
    let variant_class = match variant {
        ButtonVariant::Primary => "border-accent bg-accent hover:bg-accent/90 text-bg2",
        ButtonVariant::Secondary => "border-line bg-bg text-text hover:bg-surface2",
        ButtonVariant::Danger => "border-danger bg-danger hover:bg-danger/90 text-bg2",
        ButtonVariant::Ghost => {
            "border-transparent bg-transparent text-dim hover:bg-surface hover:text-text"
        }
        ButtonVariant::AccentSubtle => {
            "border-accent/30 bg-accent/10 text-accent hover:bg-accent/20"
        }
    };
    let focus_class = match variant {
        ButtonVariant::Danger => "focus-visible:ring-danger",
        _ => "focus-visible:ring-accent",
    };

    cn!(
        "inline-flex min-h-touch-target items-center justify-center gap-2 border font-semibold cursor-pointer motion-safe:transition-transform active:scale-[0.98] focus:outline-none focus-visible:ring-2 disabled:cursor-default disabled:opacity-40",
        size_class,
        variant_class,
        focus_class
    )
}

/// Renders a semantic text action with shared focus, disabled, and loading behavior.
///
/// Loading disables activation and exposes `aria-busy`. Pass icons and text as children so the
/// component can keep their spacing consistent.
#[component]
pub fn Button(
    children: Children,
    on_click: Callback<()>,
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
        aria_label,
        aria_pressed,
        aria_controls,
        aria_expanded,
        test_id,
        node_ref,
        disabled,
        loading,
    };
    let class = button_class(variant, size);

    view! {
        <ButtonElement class behavior>
            {children()}
        </ButtonElement>
    }
}

struct ButtonBehavior {
    on_click: Callback<()>,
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
fn ButtonElement(children: Children, class: String, behavior: ButtonBehavior) -> impl IntoView {
    let ButtonBehavior {
        on_click,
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
            type="button"
            class=class
            data-testid=test_id
            aria-label=aria_label
            aria-controls=aria_controls
            aria-expanded=move || aria_expanded.map(|expanded| expanded.get().to_string())
            aria-pressed=move || aria_pressed.map(|pressed| pressed.get().to_string())
            aria-busy=move || loading.get().to_string()
            aria-disabled=move || (disabled.get() || loading.get()).to_string()
            prop:disabled=move || disabled.get() || loading.get()
            on:click=move |_| on_click.run(())
        >
            <span
                class="h-4 w-4 shrink-0 rounded-full border-2 border-current border-r-transparent motion-safe:animate-spin"
                class:hidden=move || !loading.get()
                aria-hidden="true"
            ></span>
            {children}
        </button>
    }
}
