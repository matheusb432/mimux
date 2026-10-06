/// Whether a terminal attachment's viewer is showing it.
///
/// A hidden attachment stops sizing windows it shares with other clients, so they keep their
/// own size while it remains connected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalVisibility {
    Shown,
    Hidden,
}
