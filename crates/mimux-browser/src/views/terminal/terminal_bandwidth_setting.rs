use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_wire::terminal::TerminalBandwidthMode;

use super::terminal_state::TerminalSessionsContext;
use crate::{
    shared::ui::{
        card::Card, eyebrow::Eyebrow, field_label::FieldLabel, note::Note,
        settings_row::SettingsRow, toggle::Toggle,
    },
    views::settings::terminal_bandwidth_preference::TerminalBandwidthPreference,
};

#[component]
pub(crate) fn TerminalBandwidthSetting() -> impl IntoView {
    let i18n = use_i18n();
    let terminals = expect_context::<TerminalSessionsContext>();
    let preference = expect_context::<TerminalBandwidthPreference>();
    let checked = Signal::derive(move || preference.mode.get() == TerminalBandwidthMode::Low);
    view! {
        <Eyebrow>{move || t_string!(i18n, navigation.terminal)}</Eyebrow>
        <Card>
            <SettingsRow>
                <div class="terminal-bandwidth-control">
                    <FieldLabel
                        for_id="terminal-low-bandwidth"
                        label=Signal::derive(move || {
                            t_string!(i18n, terminal.low_bandwidth).to_owned()
                        })
                        hint=Signal::derive(move || {
                            t_string!(i18n, terminal.bandwidth_help).to_owned()
                        })
                    />
                    <Toggle
                        id="terminal-low-bandwidth"
                        checked
                        on_change=preference.set_enabled
                        aria_label=t_string!(i18n, terminal.low_bandwidth)
                    />
                </div>
            </SettingsRow>
        </Card>
        <Show when=move || checked.get()>
            <Note attr:role="status">
                {move || {
                    terminals
                        .sessions
                        .with(|sessions| {
                            let sessions = sessions.sessions();
                            if sessions.is_empty() {
                                t_string!(i18n, terminal.bandwidth_next_session).to_owned()
                            } else if sessions
                                .iter()
                                .any(|session| {
                                    session.is_interactive() && session.bandwidth_accepted.is_none()
                                })
                            {
                                t_string!(i18n, terminal.bandwidth_unavailable).to_owned()
                            } else if sessions
                                .iter()
                                .any(|session| {
                                    !session.is_interactive()
                                        || session.bandwidth_accepted
                                            != Some(TerminalBandwidthMode::Low)
                                })
                            {
                                t_string!(i18n, terminal.bandwidth_waiting).to_owned()
                            } else {
                                t_string!(i18n, terminal.bandwidth_active).to_owned()
                            }
                        })
                }}
            </Note>
        </Show>
        <Show when=move || preference.persistence_failed.get()>
            <Note>{move || t_string!(i18n, terminal.bandwidth_persistence_failed)}</Note>
        </Show>
    }
}
