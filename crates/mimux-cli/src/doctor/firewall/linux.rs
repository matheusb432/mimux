//! ufw, Ubuntu's firewall, whose configuration file says whether it is on; its rules are readable
//! only as root.

use mimux_models::connections::ConfiguredServerPort;

use crate::doctor::report::{Check, CheckId};

#[cfg(target_os = "linux")]
const UFW_CONFIGURATION: &str = "/etc/ufw/ufw.conf";

#[cfg(target_os = "linux")]
pub(super) fn check(port: ConfiguredServerPort) -> Check {
    ufw_check(
        port,
        std::fs::read_to_string(UFW_CONFIGURATION).ok().as_deref(),
    )
}

/// `configuration` is ufw's configuration file, when it has one.
fn ufw_check(port: ConfiguredServerPort, configuration: Option<&str>) -> Check {
    let enabled = configuration.is_some_and(|configuration| {
        configuration.lines().any(|line| {
            line.trim()
                .strip_prefix("ENABLED=")
                .is_some_and(|value| value.trim_matches(['"', '\'']).eq_ignore_ascii_case("yes"))
        })
    });
    if enabled {
        Check::warn(
            CheckId::Firewall,
            format!(
                "ufw is on, and only root can read its rules, so this check cannot tell whether it \
                 lets UDP port {port} in for terminal streams."
            ),
            format!(
                "Let phones on the tailnet in with \
                 `sudo ufw allow in on tailscale0 to any port {port} proto udp`, and phones on the \
                 LAN through a rule of the same port while LAN access is on."
            ),
        )
    } else {
        Check::pass(
            CheckId::Firewall,
            format!(
                "ufw is off; another firewall on this machine has to let UDP port {port} in for \
                 phones to open terminals."
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doctor::report::CheckStatus;

    #[test]
    fn an_enabled_ufw_warns_with_the_rule_to_add_and_any_other_state_passes() {
        let port = ConfiguredServerPort::try_new(7681).unwrap();

        let enabled = ufw_check(port, Some("# comment\nENABLED=yes\nLOGLEVEL=low\n"));
        assert_eq!(enabled.status(), CheckStatus::Warn);
        assert!(
            enabled
                .fix()
                .unwrap()
                .contains("sudo ufw allow in on tailscale0 to any port 7681 proto udp")
        );
        for configuration in [None, Some("ENABLED=no\n"), Some("#ENABLED=yes\n")] {
            assert_eq!(
                ufw_check(port, configuration).status(),
                CheckStatus::Pass,
                "{configuration:?}"
            );
        }
    }
}
