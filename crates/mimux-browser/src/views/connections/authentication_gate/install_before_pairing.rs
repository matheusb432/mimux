//! The screen a phone browser shows before pairing, which sends the user to the Home Screen app.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::connections::PairingCredential;

use super::ConnectionSession;
use crate::shared::{
    clipboard,
    error::log_error,
    ui::{
        button::{Button, ButtonVariant},
        lucide_icon::LucideIcon,
    },
};

#[component]
pub(super) fn InstallBeforePairing(session: ConnectionSession) -> impl IntoView {
    let i18n = use_i18n();
    let linked_code = session.linked_code.get_value();
    let paired_by = if linked_code.is_some() {
        InstalledAppPairing::PasteLinkedCode
    } else {
        InstalledAppPairing::EnterCode
    };
    view! {
        <div data-testid="install-before-pairing" class="connection-install">
            <h2 class="connection-title">{t_string!(i18n, connections.install_title)}</h2>
            <p class="connection-description">{t_string!(i18n, connections.install_hint)}</p>
            {linked_code.map(|code| view! { <LinkedPairingCode code /> })}
            <InstallationGuide paired_by />
            {(paired_by == InstalledAppPairing::PasteLinkedCode)
                .then(|| {
                    view! {
                        <p class="connection-description">
                            {t_string!(i18n, connections.install_browser_spends_code)}
                        </p>
                    }
                })}
            <Button
                variant=ButtonVariant::Secondary
                on_click=Callback::new(move |()| session.install_first.set(false))
            >
                {t_string!(i18n, connections.continue_browser)}
            </Button>
        </div>
    }
}

/// How the installed app gets its code, which the last installation step names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InstalledAppPairing {
    /// The user copies the code a pairing link brought and pastes it in the app.
    PasteLinkedCode,
    /// The user reads the code from the computer.
    EnterCode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CodeCopy {
    Idle,
    Copying,
    Copied,
    Failed,
}

#[component]
fn LinkedPairingCode(code: PairingCredential) -> impl IntoView {
    let i18n = use_i18n();
    let digits = code.expose().to_owned();
    let copy_state = RwSignal::new(CodeCopy::Idle);
    let copy = {
        let digits = digits.clone();
        Callback::new(move |()| {
            let copy = clipboard::copy_text(&digits);
            copy_state.set(CodeCopy::Copying);
            spawn_local(async move {
                let outcome = match copy.await {
                    Ok(()) => CodeCopy::Copied,
                    Err(error) => {
                        log_error("copying the pairing code failed", error);
                        CodeCopy::Failed
                    }
                };
                let _ = copy_state.try_set(outcome);
            });
        })
    };
    view! {
        <div class="connection-linked-code" data-testid="install-pairing-code">
            <p class="connection-linked-code-label">
                {t_string!(i18n, connections.install_code_label)}
            </p>
            <div class="connection-linked-code-row">
                <p class="connection-pairing-digits" data-testid="install-pairing-digits">
                    {digits}
                </p>
                <Button
                    variant=ButtonVariant::Secondary
                    on_click=copy
                    loading=Signal::derive(move || copy_state.get() == CodeCopy::Copying)
                    test_id="install-copy-code"
                >
                    <LucideIcon icon=icondata::LuCopy size=16 />
                    {t_string!(i18n, connections.copy_code)}
                </Button>
            </div>
            <p
                role="status"
                class="connection-linked-code-status"
                data-state=move || match copy_state.get() {
                    CodeCopy::Failed => "failed",
                    CodeCopy::Copied => "copied",
                    CodeCopy::Idle | CodeCopy::Copying => "idle",
                }
            >
                {move || match copy_state.get() {
                    CodeCopy::Copied => t_string!(i18n, connections.code_copied),
                    CodeCopy::Failed => t_string!(i18n, connections.code_copy_failed),
                    CodeCopy::Idle | CodeCopy::Copying => "",
                }}
            </p>
        </div>
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InstallPlatform {
    Apple,
    Android,
    Other,
}

impl InstallPlatform {
    fn from_browser(user_agent: &str, touch_points: i32) -> Self {
        if user_agent.contains("iPhone")
            || user_agent.contains("iPad")
            || user_agent.contains("iPod")
            || (user_agent.contains("Macintosh") && touch_points > 1)
        {
            Self::Apple
        } else if user_agent.contains("Android") {
            Self::Android
        } else {
            Self::Other
        }
    }
}

#[component]
fn InstallationGuide(paired_by: InstalledAppPairing) -> impl IntoView {
    let i18n = use_i18n();
    let platform = web_sys::window().map_or(InstallPlatform::Other, |window| {
        let navigator = window.navigator();
        InstallPlatform::from_browser(
            &navigator.user_agent().unwrap_or_default(),
            navigator.max_touch_points(),
        )
    });
    view! {
        <InstallPlatformSteps platform paired_by />
        <details>
            <summary class="connection-details-toggle">
                {t_string!(i18n, connections.other_device)}
            </summary>
            {(platform != InstallPlatform::Apple)
                .then(|| {
                    view! {
                        <h3 class="connection-heading">
                            {t_string!(i18n, connections.apple_devices)}
                        </h3>
                        <InstallPlatformSteps platform=InstallPlatform::Apple paired_by />
                    }
                })}
            {(platform != InstallPlatform::Android)
                .then(|| {
                    view! {
                        <h3 class="connection-heading">"Android"</h3>
                        <InstallPlatformSteps platform=InstallPlatform::Android paired_by />
                    }
                })}
        </details>
    }
}

#[component]
fn InstallPlatformSteps(
    platform: InstallPlatform,
    paired_by: InstalledAppPairing,
) -> impl IntoView {
    let i18n = use_i18n();
    let instruction = match platform {
        InstallPlatform::Apple => {
            t_string!(i18n, connections.install_apple)
        }
        InstallPlatform::Android => {
            t_string!(i18n, connections.install_android)
        }
        InstallPlatform::Other => {
            t_string!(i18n, connections.install_other)
        }
    };
    let pairing = match paired_by {
        InstalledAppPairing::PasteLinkedCode => t_string!(i18n, connections.install_paste),
        InstalledAppPairing::EnterCode => t_string!(i18n, connections.install_enter),
    };
    view! {
        <ol class="connection-install-steps">
            <li>{instruction}</li>
            <li>{t_string!(i18n, connections.install_open)}</li>
            <li>{pairing}</li>
        </ol>
    }
}

#[cfg(test)]
mod tests {
    use super::InstallPlatform;

    #[test]
    fn installation_instructions_follow_the_device() {
        for agent in ["Mozilla iPhone", "Mozilla iPad", "Mozilla iPod"] {
            assert_eq!(
                InstallPlatform::from_browser(agent, 1),
                InstallPlatform::Apple
            );
        }
        assert_eq!(
            InstallPlatform::from_browser("Mozilla Macintosh", 5),
            InstallPlatform::Apple
        );
        assert_eq!(
            InstallPlatform::from_browser("Mozilla Macintosh", 0),
            InstallPlatform::Other
        );
        assert_eq!(
            InstallPlatform::from_browser("Mozilla Android", 5),
            InstallPlatform::Android
        );
        assert_eq!(
            InstallPlatform::from_browser("Mozilla Linux", 0),
            InstallPlatform::Other
        );
    }
}
