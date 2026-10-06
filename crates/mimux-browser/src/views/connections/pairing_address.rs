use mimux_models::connections::{ConnectionOrigin, LanStatus, TailscaleAccess};

/// Connection a phone uses to reach this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PairingRoute {
    Tailscale,
    Lan,
}

/// One address a phone can pair through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PairingAddress {
    pub(super) origin: ConnectionOrigin,
    pub(super) route: PairingRoute,
}

impl PairingAddress {
    /// Labels the address with its route for the address picker.
    pub(super) fn label(&self) -> String {
        let route = match self.route {
            PairingRoute::Tailscale => "Tailscale",
            PairingRoute::Lan => "LAN",
        };
        format!("{route} · {}", self.origin.as_str())
    }
}

/// Lists pairing addresses in preference order: Tailscale HTTPS, then running LAN addresses.
pub(super) fn pairing_addresses(
    tailscale: &TailscaleAccess,
    lan: &LanStatus,
) -> Vec<PairingAddress> {
    let tailscale = match tailscale {
        TailscaleAccess::Enabled(origin) => Some(PairingAddress {
            origin: origin.as_origin().clone(),
            route: PairingRoute::Tailscale,
        }),
        TailscaleAccess::Available
        | TailscaleAccess::Conflict(_)
        | TailscaleAccess::Unavailable(_) => None,
    };
    let lan_origins = lan.ip_origins.iter().filter(|_| lan.enabled);
    tailscale
        .into_iter()
        .chain(lan_origins.map(|origin| PairingAddress {
            origin: origin.clone(),
            route: PairingRoute::Lan,
        }))
        .collect()
}

#[cfg(test)]
mod tests {
    use mimux_models::connections::{TailscaleUnavailable, TailscaleUnavailableReason};

    use super::*;

    fn origin(value: &str) -> ConnectionOrigin {
        ConnectionOrigin::parse(value).unwrap()
    }

    fn lan(enabled: bool) -> LanStatus {
        LanStatus {
            enabled,
            configured_enabled: enabled,
            port: 7682,
            ip_origins: vec![
                origin("http://192.168.1.20:7682"),
                origin("http://10.0.0.4:7682"),
            ],
            issue: None,
        }
    }

    fn routes(addresses: &[PairingAddress]) -> Vec<(&str, PairingRoute)> {
        addresses
            .iter()
            .map(|address| (address.origin.as_str(), address.route))
            .collect()
    }

    #[test]
    fn tailscale_https_precedes_running_lan_addresses() {
        let tailscale = TailscaleAccess::Enabled(
            mimux_models::connections::HttpsConnectionOrigin::try_new("https://box.example.ts.net")
                .unwrap(),
        );

        assert_eq!(
            routes(&pairing_addresses(&tailscale, &lan(true))),
            [
                ("https://box.example.ts.net", PairingRoute::Tailscale),
                ("http://192.168.1.20:7682", PairingRoute::Lan),
                ("http://10.0.0.4:7682", PairingRoute::Lan),
            ]
        );
        assert_eq!(
            routes(&pairing_addresses(&tailscale, &lan(false))),
            [("https://box.example.ts.net", PairingRoute::Tailscale)]
        );
    }

    #[test]
    fn unusable_tailscale_and_stopped_lan_offer_no_addresses() {
        for tailscale in [
            TailscaleAccess::Available,
            TailscaleAccess::Conflict("port 443 is taken".to_owned()),
            TailscaleAccess::Unavailable(TailscaleUnavailable {
                reason: TailscaleUnavailableReason::NotConnected,
                message: String::new(),
            }),
        ] {
            assert_eq!(
                pairing_addresses(&tailscale, &lan(false)),
                Vec::<super::PairingAddress>::new()
            );
            assert_eq!(
                routes(&pairing_addresses(&tailscale, &lan(true)))
                    .into_iter()
                    .map(|(_, route)| route)
                    .collect::<Vec<_>>(),
                [PairingRoute::Lan, PairingRoute::Lan]
            );
        }
    }
}
