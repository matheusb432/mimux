use leptos_i18n::td_string;
use mimux_i18n::Locale;
use mimux_models::connections::{
    HttpsConnectionOrigin, TailscaleAccess, TailscaleUnavailableReason,
};

/// Tailscale HTTPS access as the Connections screen presents it.
#[derive(Clone, Debug)]
pub(super) enum SecureAccess {
    Enabled(HttpsConnectionOrigin),
    Available,
    /// Tailscale needs work on this computer; `diagnostic` is the CLI's technical detail.
    NeedsSetup {
        setup: SecureAccessSetup,
        diagnostic: String,
    },
}

impl SecureAccess {
    /// Reports whether the Tailscale toggle can change the mapping.
    pub(super) const fn can_toggle(&self) -> bool {
        matches!(self, Self::Enabled(_) | Self::Available)
    }
}

impl From<TailscaleAccess> for SecureAccess {
    fn from(access: TailscaleAccess) -> Self {
        match access {
            TailscaleAccess::Enabled(origin) => Self::Enabled(origin),
            TailscaleAccess::Available => Self::Available,
            TailscaleAccess::Conflict(diagnostic) => Self::NeedsSetup {
                setup: SecureAccessSetup::Conflict,
                diagnostic,
            },
            TailscaleAccess::Unavailable(error) => Self::NeedsSetup {
                setup: SecureAccessSetup::from_reason(error.reason),
                diagnostic: error.message,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SecureAccessSetup {
    Install,
    Connect,
    Dns,
    Conflict,
    Update,
    Diagnose,
}

impl SecureAccessSetup {
    pub(super) const fn from_reason(reason: TailscaleUnavailableReason) -> Self {
        match reason {
            TailscaleUnavailableReason::NotInstalled => Self::Install,
            TailscaleUnavailableReason::NotConnected => Self::Connect,
            TailscaleUnavailableReason::DnsUnavailable
            | TailscaleUnavailableReason::HttpsUnavailable => Self::Dns,
            TailscaleUnavailableReason::VersionUnsupported
            | TailscaleUnavailableReason::CliIncompatible => Self::Update,
            TailscaleUnavailableReason::NodeMissing
            | TailscaleUnavailableReason::CommandFailed
            | TailscaleUnavailableReason::CommandTimedOut => Self::Diagnose,
        }
    }

    pub(super) fn summary(self, locale: Locale) -> &'static str {
        match self {
            Self::Install => td_string!(locale, connections.setup_install_summary),
            Self::Connect => td_string!(locale, connections.setup_connect_summary),
            Self::Dns => td_string!(locale, connections.setup_dns_summary),
            Self::Conflict => td_string!(locale, connections.setup_conflict_summary),
            Self::Update => td_string!(locale, connections.setup_update_summary),
            Self::Diagnose => td_string!(locale, connections.setup_diagnose_summary),
        }
    }

    pub(super) fn instruction(self, locale: Locale) -> &'static str {
        match self {
            Self::Install => {
                td_string!(locale, connections.setup_install_instruction)
            }
            Self::Connect => {
                td_string!(locale, connections.setup_connect_instruction)
            }
            Self::Dns => {
                td_string!(locale, connections.setup_dns_instruction)
            }
            Self::Conflict => {
                td_string!(locale, connections.setup_conflict_instruction)
            }
            Self::Update => {
                td_string!(locale, connections.setup_update_instruction)
            }
            Self::Diagnose => {
                td_string!(locale, connections.setup_diagnose_instruction)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::connections::TailscaleUnavailable;

    use super::*;

    fn setup(access: TailscaleAccess) -> Option<SecureAccessSetup> {
        match SecureAccess::from(access) {
            SecureAccess::NeedsSetup { setup, .. } => Some(setup),
            SecureAccess::Enabled(_) | SecureAccess::Available => None,
        }
    }

    #[test]
    fn setup_depends_on_the_reason_even_when_diagnostics_are_misleading_or_translated() {
        for (reason, expected) in [
            (
                TailscaleUnavailableReason::NotInstalled,
                SecureAccessSetup::Install,
            ),
            (
                TailscaleUnavailableReason::NotConnected,
                SecureAccessSetup::Connect,
            ),
            (
                TailscaleUnavailableReason::DnsUnavailable,
                SecureAccessSetup::Dns,
            ),
            (
                TailscaleUnavailableReason::HttpsUnavailable,
                SecureAccessSetup::Dns,
            ),
            (
                TailscaleUnavailableReason::VersionUnsupported,
                SecureAccessSetup::Update,
            ),
            (
                TailscaleUnavailableReason::CliIncompatible,
                SecureAccessSetup::Update,
            ),
            (
                TailscaleUnavailableReason::NodeMissing,
                SecureAccessSetup::Diagnose,
            ),
            (
                TailscaleUnavailableReason::CommandFailed,
                SecureAccessSetup::Diagnose,
            ),
            (
                TailscaleUnavailableReason::CommandTimedOut,
                SecureAccessSetup::Diagnose,
            ),
        ] {
            for message in [
                "",
                "Diagnóstico traduzido",
                "not installed offline tailscaled MagicDNS HTTPS certificates too old matching mimux",
            ] {
                let access = TailscaleAccess::Unavailable(TailscaleUnavailable {
                    reason,
                    message: message.to_owned(),
                });
                assert_eq!(setup(access), Some(expected));
            }
        }
        assert_eq!(
            setup(TailscaleAccess::Conflict("port in use".to_owned())),
            Some(SecureAccessSetup::Conflict)
        );
    }

    #[test]
    fn usable_tailscale_needs_no_setup() {
        assert_eq!(setup(TailscaleAccess::Available), None);
        let origin = HttpsConnectionOrigin::try_new("https://box.example.ts.net").unwrap();
        assert!(matches!(
            SecureAccess::from(TailscaleAccess::Enabled(origin.clone())),
            SecureAccess::Enabled(address) if address == origin
        ));
    }
}
