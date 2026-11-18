//! User-private local IPC for native git-tools processes.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub use unix::{LocalEndpoint, listener::LocalListener};
#[cfg(windows)]
pub use windows::{LocalEndpoint, LocalListener};

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("cannot access gtl's local endpoint")]
    LocalEndpoint(#[from] std::io::Error),
    #[error("could not connect to the git module on gtl's local endpoint")]
    Transport(#[from] tonic::transport::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Navigation and focus intents delivered to the user's existing native viewer.
pub struct GuiActivation {
    pub opens_diff: bool,
    pub focuses_window: bool,
}

impl GuiActivation {
    pub(crate) const fn encode(self) -> [u8; 2] {
        [
            1,
            (self.opens_diff as u8) | ((self.focuses_window as u8) << 1),
        ]
    }

    pub(crate) fn decode(bytes: [u8; 2]) -> std::io::Result<Self> {
        if bytes[0] != 1 || bytes[1] > 3 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid GUI activation",
            ));
        }
        Ok(Self {
            opens_diff: bytes[1] & 1 != 0,
            focuses_window: bytes[1] & 2 != 0,
        })
    }
}

#[derive(Debug)]
/// Whether this process owns the native viewer endpoint or activated its existing owner.
pub enum GuiInstance {
    First(ActivationListener),
    AlreadyRunning,
}

impl GuiInstance {
    /// Claims the private endpoint, or delivers activation to its owner within `timeout`.
    pub async fn claim(
        endpoint: &LocalEndpoint,
        activation: GuiActivation,
        timeout: std::time::Duration,
    ) -> std::io::Result<Self> {
        #[cfg(unix)]
        return unix::gui_instance::claim(endpoint, activation, timeout).await;
        #[cfg(windows)]
        return windows::gui_instance::claim(endpoint, activation, timeout).await;
    }
}

#[cfg(unix)]
pub use unix::gui_instance::ActivationListener;
#[cfg(windows)]
pub use windows::gui_instance::ActivationListener;
