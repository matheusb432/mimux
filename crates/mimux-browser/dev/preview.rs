use leptos::prelude::*;

use crate::{
    application_theme_context::provide_theme,
    application_theme_palette::{BUILTINS, resolve_theme_id},
    file_icon::provide_file_icon_assets,
};

#[component]
pub fn ComponentPreview(children: Children) -> impl IntoView {
    let theme = provide_theme();
    let theme_name = theme.name;
    let set_theme_name = theme.set_name;
    provide_file_icon_assets(Signal::derive(|| {
        Some(mimux_models::FileIconTheme::default())
    }));

    view! {
        <div id="app" data-component-preview-root>
            <label data-component-preview-theme>
                <span>"Theme"</span>
                <select
                    aria-label="Preview theme"
                    prop:value=move || resolve_theme_id(&theme_name.get())
                    on:change=move |event| set_theme_name.set(event_target_value(&event))
                >
                    {BUILTINS
                        .iter()
                        .copied()
                        .map(|option| {
                            view! { <option value=option.id>{option.label}</option> }
                        })
                        .collect_view()}
                </select>
            </label>
            <div data-component-preview-stage>{children()}</div>
        </div>
    }
}
