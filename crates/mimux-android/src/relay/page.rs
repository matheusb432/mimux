//! The relay's page: each computer as a card in the app's Cards look, in Paper while the browser
//! prefers light and Mimux while it prefers dark, with the app's states and progress wording. The
//! page is whole in itself apart from the fonts the relay also serves, and refreshes its cards
//! from the relay every few seconds.

use std::{fmt::Write as _, time::Duration};

use mimux_models::phone_relay::{
    PHONE_RELAY_CHECKING_READ_INTERVAL, PHONE_RELAY_READ_INTERVAL, PHONE_WAKE_DURATION_TYPICAL,
};

use crate::{
    home::{ComputerState, HomeState, PhoneNetwork},
    relay::wording::{Wording, message},
    screens::ComputerKind,
};

/// How often the page asks for its cards again while it shows.
pub const PAGE_REFRESH_INTERVAL: Duration = PHONE_RELAY_READ_INTERVAL;

/// The Inter weights the page draws in, by the path the relay serves each at.
pub const FONTS: [(&str, &[u8]); 4] = [
    (
        "/fonts/inter-400.otf",
        include_bytes!("../../fonts/Inter-Regular.otf"),
    ),
    (
        "/fonts/inter-500.otf",
        include_bytes!("../../fonts/Inter-Medium.otf"),
    ),
    (
        "/fonts/inter-600.otf",
        include_bytes!("../../fonts/Inter-SemiBold.otf"),
    ),
    (
        "/fonts/inter-700.otf",
        include_bytes!("../../fonts/Inter-Bold.otf"),
    ),
];

/// Where the page asks for its cards, and the computers' path its wakes go under.
pub const COMPUTERS_PATH: &str = "/computers";

/// The whole page for `home`.
#[must_use]
pub fn page(home: &HomeState, wording: Wording) -> String {
    let say = |text: &str| escape(&wording.say(text, &[]));
    let refresh_milliseconds = PAGE_REFRESH_INTERVAL.as_millis();
    let checking_milliseconds = PHONE_RELAY_CHECKING_READ_INTERVAL.as_millis();
    format!(
        r##"<!doctype html>
<html lang="{language}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<meta name="color-scheme" content="light dark">
<meta name="theme-color" content="#f3eee4" media="(prefers-color-scheme: light)">
<meta name="theme-color" content="#1f2430" media="(prefers-color-scheme: dark)">
<meta name="referrer" content="no-referrer">
<title>Mimux</title>
<style>{STYLE}</style>
</head>
<body data-unanswered="{unanswered}" data-refresh-ms="{refresh_milliseconds}" data-checking-ms="{checking_milliseconds}">
<header class="app-bar"><h1>Mimux</h1></header>
<main>
<div id="computers">{computers}</div>
<p id="message" class="message" role="status" hidden></p>
</main>
<footer class="relay-line">{relay_icon}<div><p class="sentence">{served_by}</p><p class="body">{served_by_body}</p></div></footer>
<script>{SCRIPT}</script>
</body>
</html>
"##,
        language = wording.language().tag(),
        unanswered = say(message::PAGE_UNANSWERED),
        computers = computers(home, wording),
        relay_icon = icon(RELAY_ICON),
        served_by = say(message::PAGE_SERVED_BY),
        served_by_body = say(message::PAGE_SERVED_BY_BODY),
    )
}

/// The page's cards for `home`, and the notice above them when the phone cannot wake from where
/// it is, as the page replaces them.
#[must_use]
pub fn computers(home: &HomeState, wording: Wording) -> String {
    let say = |text: &str| escape(&wording.say(text, &[]));
    if home.computers.is_empty() {
        return format!(
            r#"<section class="empty"><div class="empty-mark">{plug}</div><h2>{title}</h2><p>{body}</p></section>"#,
            plug = icon(PLUG_ICON),
            title = say(message::PAGE_NO_COMPUTERS),
            body = say(message::PAGE_NO_COMPUTERS_BODY),
        );
    }
    let mut html = String::new();
    let notice = match home.network {
        PhoneNetwork::Home => None,
        PhoneNetwork::Elsewhere => Some((
            message::PAGE_NOT_ON_HOME_WIFI,
            message::PAGE_NOT_ON_HOME_WIFI_BODY,
        )),
        PhoneNetwork::Unknown => Some((
            message::PAGE_NETWORK_UNKNOWN,
            message::PAGE_NETWORK_UNKNOWN_BODY,
        )),
    };
    if let Some((title, body)) = notice {
        let _ = write!(
            html,
            r#"<section class="notice panel tone-warning"><div><h2 class="notice-title">{icon}{title}</h2><p>{body}</p></div></section>"#,
            icon = icon(WIFI_OFF_ICON),
            title = say(title),
            body = say(body),
        );
    }
    let can_wake = home.network == PhoneNetwork::Home;
    for computer in &home.computers {
        let name = escape(computer.name.as_str());
        let disabled = if can_wake { "" } else { " disabled" };
        let (tone, tag) = state_tag(computer.state);
        let aside = match computer.state {
            ComputerState::Asleep { since: Some(since) } => format!(
                r#"<span class="aside">{}</span>"#,
                escape(&wording.say(message::SINCE, &[&since.to_string()]))
            ),
            ComputerState::Woke { after } => format!(
                r#"<span class="aside tone-success">{}</span>"#,
                escape(&wording.say(message::WOKE_IN, &[&after.as_secs().to_string()]))
            ),
            _ => String::new(),
        };
        let action = match computer.state {
            ComputerState::Asleep { .. } | ComputerState::Unknown => {
                format!(
                    r#"<button class="button" type="button" data-wake="{name}"{disabled}>{power}<span>{label}</span></button>"#,
                    power = icon(POWER_ICON),
                    label = escape(&wording.say(message::WAKE, &[computer.name.as_str()])),
                )
            }
            ComputerState::Waking { elapsed } => {
                let typical = PHONE_WAKE_DURATION_TYPICAL.as_secs();
                let percent = (elapsed.as_secs_f32() / PHONE_WAKE_DURATION_TYPICAL.as_secs_f32()
                    * 100.0)
                    .clamp(0.0, 100.0)
                    .round();
                format!(
                    r#"<div class="waking"><div class="progress" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow="{percent}"><span style="width:{percent}%"></span></div><p class="waking-line"><span>{line}</span><strong>{elapsed} s</strong></p></div>"#,
                    line = escape(&wording.say(
                        message::WAKING_USUALLY,
                        &[computer.name.as_str(), &typical.to_string()]
                    )),
                    elapsed = elapsed.as_secs(),
                )
            }
            ComputerState::WakeFailed { waited } => format!(
                r#"<section class="notice tone-danger"><div><h3 class="notice-title">{title}</h3><p>{body}</p><button class="button secondary" type="button" data-wake="{name}"{disabled}>{refresh}<span>{label}</span></button></div></section>"#,
                title = escape(&wording.say(
                    message::NO_ANSWER_AFTER,
                    &[&(waited.as_secs() / 60).to_string()]
                )),
                body = escape(&wording.say(message::CHECK_PLUGGED_IN, &[computer.name.as_str()])),
                refresh = icon(REFRESH_ICON),
                label = say(message::TRY_AGAIN),
            ),
            ComputerState::Awake | ComputerState::Woke { .. } | ComputerState::Checking => {
                String::new()
            }
        };
        let kind_icon = if computer.kind == ComputerKind::Laptop {
            LAPTOP_ICON
        } else {
            DESKTOP_ICON
        };
        let _ = write!(
            html,
            r#"<article class="card" aria-busy="{checking}"><div class="card-head"><div class="kind">{kind}</div><div class="identity"><div class="name-row"><h2 class="name">{name}</h2>{aside}</div><span class="tag tone-{tone}">{tag}</span></div></div>{action}</article>"#,
            checking = computer.state == ComputerState::Checking,
            kind = icon(kind_icon),
            tag = say(tag),
        );
    }
    html
}

/// `text` with the characters HTML gives a meaning to written as references, for text and
/// quoted attribute values alike.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

/// A line icon on the app's 24-unit grid, in the colour of the text around it.
fn icon(path: &str) -> String {
    format!(
        r#"<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="{path}"/></svg>"#
    )
}

// The app's icons, from ui/components/icon.slint.
const POWER_ICON: &str = "M12 2v10M18.4 6.6a9 9 0 1 1-12.77.04";
const REFRESH_ICON: &str = "M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8M21 3v5h-5";
const WIFI_OFF_ICON: &str = "M12 20h.01M8.5 16.429a5 5 0 0 1 7 0M5 12.859a10 10 0 0 1 5.17-2.69M19 12.859a10 10 0 0 0-2.007-1.523M2 8.82a15 15 0 0 1 4.177-2.643M22 8.82a15 15 0 0 0-11.288-3.764M2 2l20 20";
const DESKTOP_ICON: &str =
    "M4 3h16a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM8 21h8M12 17v4";
const LAPTOP_ICON: &str = "M18 5a2 2 0 0 1 2 2v8.526a2 2 0 0 0 .212.897l1.068 2.127a1 1 0 0 1-.9 1.45H3.62a1 1 0 0 1-.9-1.45l1.068-2.127A2 2 0 0 0 4 15.526V7a2 2 0 0 1 2-2zM20.054 15.987H3.946";
const PLUG_ICON: &str = "M12 22v-5M9 8V2M15 8V2M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8z";
const RELAY_ICON: &str = "M4.9 19.1C1 15.2 1 8.8 4.9 4.9M7.8 16.2c-2.3-2.3-2.3-6.1 0-8.5M14 12a2 2 0 1 1-4 0a2 2 0 1 1 4 0zM16.2 7.8c2.3 2.3 2.3 6.1 0 8.5M19.1 4.9C23 8.8 23 15.1 19.1 19";

const STYLE: &str = include_str!("page.css");
const SCRIPT: &str = include_str!("page.js");

fn state_tag(state: ComputerState) -> (&'static str, &'static str) {
    match state {
        ComputerState::Awake | ComputerState::Woke { .. } => ("success", message::AWAKE),
        ComputerState::Checking => ("accent", message::CHECKING),
        ComputerState::Unknown => ("neutral", message::UNKNOWN),
        ComputerState::Asleep { .. } => ("neutral", message::ASLEEP_OR_OFF),
        ComputerState::Waking { .. } => ("accent", message::WAKING),
        ComputerState::WakeFailed { .. } => ("danger", message::DIDNT_WAKE),
    }
}

#[cfg(test)]
mod tests {
    use super::escape;

    #[test]
    fn escaping_leaves_no_markup_in_text_or_attribute_values() {
        assert_eq!(
            escape(r#"<b class="x">Tom's & co</b>"#),
            "&lt;b class=&quot;x&quot;&gt;Tom&#39;s &amp; co&lt;/b&gt;"
        );
        assert_eq!(escape("tower"), "tower");
    }
}
