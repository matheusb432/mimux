//! Computers combines the workspace's answers and the home phone's checks. The phone's
//! session works independently of the workspace so it can wake the first box and run while locked.

pub(crate) mod computer_card;
pub(crate) mod home_phone_view;
pub(crate) mod kept_relay;
mod relay_session;
mod workspace;

/// Where the screen lives.
pub(crate) const HOME_PHONE_PATH: &str = "/home-phone";
