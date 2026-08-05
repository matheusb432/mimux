mod terminal_renderer_contract;
mod xterm_renderer;

pub(in crate::views::terminal) use terminal_renderer_contract::{
    TerminalRenderer, TerminalRendererConfig, TerminalRendererTheme, create_terminal_renderer,
};
