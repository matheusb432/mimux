use leptos::prelude::*;

use super::SettingsNavigation;
use crate::shared::{
    theme::{BUILTINS, ThemeContext, resolve_theme_id},
    ui::{AppBar, Card, Eyebrow, FieldLabel, LinkRow, Note, RadioIndicator, ScreenBody},
};

#[component]
pub fn ApplicationSettingsView() -> impl IntoView {
    let navigation = use_context::<SettingsNavigation>().expect("SettingsNavigation ctx");
    let theme = use_context::<ThemeContext>().expect("ThemeContext");

    let active = move || resolve_theme_id(&theme.name.get());

    let rows = BUILTINS
        .iter()
        .map(|o| {
            let (id, label) = (o.id, o.label);
            view! {
                <button
                    class="settings-trow flex items-center gap-3 w-full text-left cursor-pointer text-inherit [font:inherit] bg-transparent border-0 border-b border-line last:border-b-0 py-2.5 px-3.5"
                    on:click=move |_| theme.set_name.set(id.to_string())
                >
                    // Resolve the preview against its own theme rather than the active theme.
                    <span data-theme=id class="w-4 h-4 rounded-full bg-accent"></span>
                    <FieldLabel label=label />
                    <RadioIndicator active=Signal::derive(move || active() == id) />
                </button>
            }
        })
        .collect_view();

    view! {
        <div class="screen">
            <AppBar title="Settings" on_back=Callback::new(move |()| navigation.back()) />
            <ScreenBody class="flex-1 min-h-0 overflow-auto flex flex-col pt-1.5 px-3.5 pb-[18px] [&>*]:shrink-0">
                <Eyebrow>"appearance · theme"</Eyebrow>
                <Card>{rows}</Card>

                <Eyebrow>"terminal"</Eyebrow>
                <Card>
                    <LinkRow
                        label="Terminal"
                        hint="font size and keyboard shortcuts"
                        on_click=Callback::new(move |()| navigation.open_terminal())
                    />
                </Card>

                <Eyebrow>"profiles"</Eyebrow>
                <Card>
                    <LinkRow
                        label="Profiles"
                        hint="projects, file access, and tab appearance"
                        on_click=Callback::new(move |()| navigation.open_profiles())
                    />
                </Card>
                <Note>"Settings are saved on this device."</Note>
            </ScreenBody>
        </div>
    }
}
