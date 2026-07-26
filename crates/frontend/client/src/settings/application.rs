use leptos::prelude::*;

use crate::{
    app::{Nav, Route, SettingsReturn},
    shared::ui::{AppBar, Card, Eyebrow, FieldLabel, LinkRow, Note, RadioIndicator, ScreenBody},
    theme::{BUILTINS, CUSTOM_ID, DEFAULT_ID, ThemeCtx},
};

const SEED_ACCENT: &str = "#34d399";

#[component]
pub fn Settings() -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;
    let settings_return = use_context::<SettingsReturn>()
        .expect("SettingsReturn ctx")
        .0;
    let theme = use_context::<ThemeCtx>().expect("ThemeCtx");

    // Empty first-run storage resolves to Slate.
    let active = move || {
        let cur = theme.name.get();
        if cur.is_empty() {
            DEFAULT_ID.to_string()
        } else {
            cur
        }
    };
    let accent_value = move || {
        let a = theme.accent.get();
        if a.is_empty() {
            SEED_ACCENT.to_string()
        } else {
            a
        }
    };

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
            <AppBar
                title="Settings"
                on_back=Callback::new(move |()| nav.set(settings_return.get_untracked()))
            />
            <ScreenBody class="flex-1 min-h-0 overflow-auto flex flex-col pt-1.5 px-3.5 pb-[18px] [&>*]:shrink-0">
                <Eyebrow>"appearance · theme"</Eyebrow>
                <Card>{rows}</Card>

                <Eyebrow>"custom accent"</Eyebrow>
                <Card>
                    <label class="settings-trow flex items-center gap-3 w-full text-left cursor-pointer text-inherit [font:inherit] bg-transparent border-0 border-b border-line last:border-b-0 py-2.5 px-3.5">
                        <span
                            class="w-[22px] h-[22px] flex-none rounded-[7px] border border-white/12"
                            style=move || format!("background:{}", accent_value())
                        ></span>
                        <FieldLabel
                            label="Accent color"
                            hint="replaces the accent on the Slate base"
                        />
                        <input
                            class="w-9 h-9 flex-none p-0 border border-line rounded-lg bg-surface2 cursor-pointer [&::-webkit-color-swatch-wrapper]:p-[3px] [&::-webkit-color-swatch]:border-0 [&::-webkit-color-swatch]:rounded-[5px]"
                            type="color"
                            prop:value=accent_value
                            on:input=move |ev| {
                                theme.set_accent.set(event_target_value(&ev));
                                theme.set_name.set(CUSTOM_ID.to_string());
                            }
                        />
                    </label>
                </Card>

                <Eyebrow>"terminal"</Eyebrow>
                <Card>
                    <LinkRow
                        label="Terminal"
                        hint="font size and keyboard shortcuts"
                        on_click=Callback::new(move |()| nav.set(Route::TerminalSettings))
                    />
                </Card>

                <Eyebrow>"tabs"</Eyebrow>
                <Card>
                    <LinkRow
                        label="Tab profiles"
                        hint="fixed tabs per project group"
                        on_click=Callback::new(move |()| nav.set(Route::TabProfileSettings))
                    />
                </Card>
                <Note>"Settings are saved on this device."</Note>
            </ScreenBody>
        </div>
    }
}
