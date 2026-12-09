//! The home phone screen: the computers a phone at home wakes, what each is doing, and their Wake
//! actions, reached through the phone's wake relay over a WebTransport session of the screen's
//! own, with no Mimux server in the path, so it works while every computer sleeps. It depends on
//! local storage, the router and the translations alone, so the lock screen shows it too.

mod computer_card;
pub(crate) mod home_phone_view;
pub(crate) mod kept_relay;
mod relay_session;

/// Where the screen lives.
pub(crate) const HOME_PHONE_PATH: &str = "/home-phone";
