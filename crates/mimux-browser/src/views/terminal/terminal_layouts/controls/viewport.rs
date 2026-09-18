use mimux_models::terminal_controls::{TerminalControlFrame, TerminalControlVariants};

#[derive(Clone, Copy)]
pub(super) struct Viewport {
    pub hidden: TerminalControlFrame,
    pub keyboard_height: f64,
    pub fit: bool,
}

pub(super) fn keyboard_height(
    variants: &TerminalControlVariants,
    screen: TerminalControlFrame,
) -> f64 {
    let hidden = variants.variant(false);
    let shown = variants.variant(true);
    let hidden_height = hidden.viewport().height() / hidden.screen().height();
    let shown_height = shown.viewport().height() / shown.screen().height();
    ((hidden_height - shown_height) * screen.height()).max(0.0)
}

pub(super) fn terminal_frame(
    hidden: TerminalControlFrame,
    keyboard_height: f64,
) -> TerminalControlFrame {
    TerminalControlFrame::try_new(hidden.width(), (hidden.height() - keyboard_height).max(1.0))
        .unwrap_or(hidden)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calibration_keeps_large_keyboard_measurements_across_save_and_reload() {
        let screen = TerminalControlFrame::try_new(414.0, 896.0).unwrap();
        let hidden = TerminalControlFrame::try_new(414.0, 768.0).unwrap();
        let shown = terminal_frame(hidden, 428.0);
        let mut variants = TerminalControlVariants::default();
        variants.variant_mut(false).rebase(hidden, screen);
        variants.variant_mut(true).rebase(shown, screen);
        assert!((keyboard_height(&variants, screen) - 428.0).abs() < 0.001);
        assert!((shown.height() - 340.0).abs() < 0.001);
        assert!((terminal_frame(hidden, 700.0).height() - 68.0).abs() < 0.001);
    }
}
