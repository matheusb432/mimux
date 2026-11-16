//! A configured host's `mimux terminal relay`, which the tests' `ssh` runs in its place: it shows
//! every session as the program in `remote-program` in the directory
//! `MIMUX_TEST_HOST_DIRECTORY` names, run by bash on a terminal of the size the hello asks for
//! with `ATTACHED=REMOTE_ATTACHED`.
//!
//! It records `<session> shown|hidden` for each hello in `remote-attachments`, waits while
//! `remote-hold` exists, and records each later visibility change in `remote-flags`. The program
//! exiting with status 255 drops the relay without announcing an end, as a lost connection does;
//! any other exit announces that the session ended.

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    linux::run()
}

#[cfg(not(target_os = "linux"))]
fn main() {}
