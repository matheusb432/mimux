//! Which server instance the clients run in a server's terminals reach.

use crate::connections::{ConfiguredServerPort, SERVER_PORT_VARIABLE};

/// The `MIMUX_PORT` a server sets in the terminals it starts, so that clients run in them, such
/// as `mimux`, `pwf`, `gtl`, and agent hooks, reach that server.
///
/// A server on the port those clients reach without the variable sets nothing, so its terminals
/// follow a later change of that port.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TerminalInstancePort {
    exported: Option<ConfiguredServerPort>,
}

impl TerminalInstancePort {
    /// Exports `server_port` unless it is `client_default_port`, the port a client resolves
    /// without `--port` or `MIMUX_PORT`; `None` means no client resolves one, such as when the
    /// configuration naming it is unreadable.
    ///
    /// # Examples
    ///
    /// ```
    /// use mimux_models::{connections::ConfiguredServerPort, terminal::TerminalInstancePort};
    ///
    /// let dev = ConfiguredServerPort::try_new(7683).unwrap();
    /// let exported = TerminalInstancePort::new(dev, Some(ConfiguredServerPort::DEFAULT));
    /// assert_eq!(exported.variable(), Some(("MIMUX_PORT", "7683".to_owned())));
    /// ```
    #[must_use]
    pub fn new(
        server_port: ConfiguredServerPort,
        client_default_port: Option<ConfiguredServerPort>,
    ) -> Self {
        Self {
            exported: (client_default_port != Some(server_port)).then_some(server_port),
        }
    }

    /// Exports `exported_port`, which a process that starts terminals for a server receives
    /// from it as that server's [`exported_port`](Self::exported_port).
    #[must_use]
    pub const fn from_exported_port(exported_port: Option<ConfiguredServerPort>) -> Self {
        Self {
            exported: exported_port,
        }
    }

    /// The port a new terminal takes, when it takes one.
    #[must_use]
    pub const fn exported_port(self) -> Option<ConfiguredServerPort> {
        self.exported
    }

    /// The variable a new terminal takes, when it takes one.
    #[must_use]
    pub fn variable(self) -> Option<(&'static str, String)> {
        self.exported
            .map(|port| (SERVER_PORT_VARIABLE, port.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(value: u16) -> ConfiguredServerPort {
        ConfiguredServerPort::try_new(value).unwrap()
    }

    #[test]
    fn a_server_on_the_clients_default_port_exports_nothing() {
        assert_eq!(
            TerminalInstancePort::new(port(7681), Some(port(7681))).variable(),
            None
        );
        assert_eq!(
            TerminalInstancePort::new(port(9000), Some(port(9000))).variable(),
            None
        );
        assert_eq!(TerminalInstancePort::default().variable(), None);
    }

    #[test]
    fn a_server_on_another_port_than_the_clients_default_exports_its_own() {
        assert_eq!(
            TerminalInstancePort::new(port(7683), Some(port(7681))).variable(),
            Some(("MIMUX_PORT", "7683".to_owned()))
        );
        assert_eq!(
            TerminalInstancePort::new(port(7681), Some(port(9000))).variable(),
            Some(("MIMUX_PORT", "7681".to_owned()))
        );
    }

    #[test]
    fn a_server_exports_its_port_when_no_client_default_resolves() {
        assert_eq!(
            TerminalInstancePort::new(port(7681), None).variable(),
            Some(("MIMUX_PORT", "7681".to_owned()))
        );
    }
}
