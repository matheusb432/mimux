//! The pointer and keyboard grabs the menu and the bounds picker hold while open, and the keys
//! they read through them.

use x11rb::{
    CURRENT_TIME, NONE,
    errors::ConnectionError,
    protocol::xproto::{
        ConnectionExt as _, EventMask, GrabMode, GrabStatus, Keycode, Keysym, Window,
    },
    rust_connection::RustConnection,
};

pub(super) const KEYSYM_ESCAPE: Keysym = 0xff1b;

/// Sends every button press and release, pointer motion, and key press to `window` until
/// `release_input`.
pub(super) fn grab_input(conn: &RustConnection, window: Window) -> anyhow::Result<()> {
    let pointer = conn
        .grab_pointer(
            false,
            window,
            EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
            NONE,
            NONE,
            CURRENT_TIME,
        )?
        .reply()?;
    anyhow::ensure!(
        pointer.status == GrabStatus::SUCCESS,
        "could not grab the pointer: {:?}",
        pointer.status
    );
    let keyboard = conn
        .grab_keyboard(
            false,
            window,
            CURRENT_TIME,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
        )?
        .reply()?;
    anyhow::ensure!(
        keyboard.status == GrabStatus::SUCCESS,
        "could not grab the keyboard: {:?}",
        keyboard.status
    );
    Ok(())
}

pub(super) fn release_input(conn: &RustConnection) -> Result<(), ConnectionError> {
    conn.ungrab_pointer(CURRENT_TIME)?;
    conn.ungrab_keyboard(CURRENT_TIME)?;
    Ok(())
}

/// The keysym `keycode` produces without modifiers, if it produces any.
pub(super) fn pressed_keysym(
    conn: &RustConnection,
    keycode: Keycode,
) -> anyhow::Result<Option<Keysym>> {
    Ok(conn
        .get_keyboard_mapping(keycode, 1)?
        .reply()?
        .keysyms
        .first()
        .copied())
}
