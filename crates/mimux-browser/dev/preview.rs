use leptos::prelude::*;

use crate::{
    application_theme_context::provide_theme,
    application_theme_palette::{BUILTINS, resolve_theme_id},
    file_icon::provide_file_icon_assets,
    lucide_icon::LucideIcon,
};

#[component]
pub fn ComponentPreview(children: Children, #[prop(optional)] wide: bool) -> impl IntoView {
    let theme = provide_theme();
    let theme_name = theme.name;
    let set_theme_name = theme.set_name;
    provide_file_icon_assets(Signal::derive(|| {
        Some(mimux_models::FileIconTheme::default())
    }));

    view! {
        <div
            id="app"
            data-component-preview-root
            data-component-preview-wide=wide.then_some("true")
        >
            <label data-component-preview-theme>
                <span>"Theme"</span>
                <span data-component-preview-theme-select>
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
                    <span aria-hidden="true">
                        <LucideIcon icon=icondata::LuChevronDown size=14 />
                    </span>
                </span>
            </label>
            <div data-component-preview-stage>{children()}</div>
        </div>
    }
}
