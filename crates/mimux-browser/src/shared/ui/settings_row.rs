use leptos::prelude::*;
use mimux_ui_contracts::test_ids;

/// Selects the density of a [`SettingsRow`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingsRowPresentation {
    /// Uses the standard settings-card row rhythm.
    #[default]
    Standard,
    /// Uses the compact rhythm of a popover menu.
    CompactMenu,
    /// Places a field below its label on phone-sized screens.
    Field,
}

/// Renders one settings or menu row, using a button when an action is provided.
#[component]
pub fn SettingsRow(
    children: Children,
    #[prop(optional)] presentation: SettingsRowPresentation,
    #[prop(optional)] on_click: Option<Callback<()>>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] selected: Signal<bool>,
    #[prop(optional, into)] role: Option<String>,
    #[prop(optional, into)] aria_label: MaybeProp<String>,
    #[prop(optional, into)] aria_checked: Option<Signal<bool>>,
    #[prop(optional, into)] aria_pressed: Option<Signal<bool>>,
    #[prop(optional, into)] aria_busy: Option<Signal<bool>>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    let standard = presentation != SettingsRowPresentation::CompactMenu;
    let field = presentation == SettingsRowPresentation::Field;
    let compact_menu = presentation == SettingsRowPresentation::CompactMenu;
    let interactive = on_click.is_some();
    let test_id = test_id.unwrap_or_else(|| test_ids::SETTINGS_ROW.value().to_owned());

    view! {
        <SettingsRowElement
            on_click
            disabled
            role
            aria_label
            aria_checked
            aria_pressed
            aria_busy
            test_id
            {..}
            class="ui-settings-row"
            class:ui-settings-row-standard=standard
            class:ui-settings-row-field=field
            class:ui-settings-row-compact=compact_menu
            class:ui-settings-row-interactive=interactive
            class:ui-settings-row-selected=move || selected.get()
        >
            {children()}
        </SettingsRowElement>
    }
}

#[component]
fn SettingsRowElement(
    children: Children,
    on_click: Option<Callback<()>>,
    disabled: Signal<bool>,
    role: Option<String>,
    aria_label: MaybeProp<String>,
    aria_checked: Option<Signal<bool>>,
    aria_pressed: Option<Signal<bool>>,
    aria_busy: Option<Signal<bool>>,
    test_id: String,
) -> impl IntoView {
    let children = children();

    if let Some(on_click) = on_click {
        view! {
            <button
                type="button"
                data-testid=test_id
                role=role
                aria-label=move || aria_label.get()
                aria-checked=move || aria_checked.map(|checked| checked.get().to_string())
                aria-pressed=move || aria_pressed.map(|pressed| pressed.get().to_string())
                aria-busy=move || aria_busy.map(|busy| busy.get().to_string())
                prop:disabled=move || disabled.get()
                on:click=move |_| on_click.run(())
            >
                {children}
            </button>
        }
        .into_any()
    } else {
        view! {
            <div
                data-testid=test_id
                role=role
                aria-label=move || aria_label.get()
                aria-checked=move || aria_checked.map(|checked| checked.get().to_string())
                aria-pressed=move || aria_pressed.map(|pressed| pressed.get().to_string())
                aria-busy=move || aria_busy.map(|busy| busy.get().to_string())
            >
                {children}
            </div>
        }
        .into_any()
    }
}
