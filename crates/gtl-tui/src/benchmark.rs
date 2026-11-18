//! In-memory production pager operations for the workspace benchmarks.

use gtl_models::tui_keybindings::TuiKeybindings;
use gtl_wire::{terminal_diff::TerminalDiff, viewer::ViewerTheme};
use ratatui::{
    Terminal,
    backend::TestBackend,
    buffer::Buffer,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
};

use crate::{
    document::Document,
    input,
    pager::{self, ComparisonSource},
    render,
    theme::ThemeStyles,
};

pub struct Pager {
    state: pager::Pager,
    terminal: Terminal<TestBackend>,
}

impl Pager {
    #[must_use]
    pub fn new(width: u16, height: u16) -> Self {
        let mut state = pager::Pager::new(
            ThemeStyles::new(ViewerTheme::Dark, true),
            ComparisonSource::Repository,
            TuiKeybindings::default(),
        );
        state.prepare_frame(width, height);
        Self {
            state,
            terminal: Terminal::new(TestBackend::new(width, height))
                .unwrap_or_else(|never| match never {}),
        }
    }

    pub fn replace(&mut self, diff: TerminalDiff) {
        self.state.replace(Document::from(diff));
    }

    pub fn resize(&mut self, width: u16, height: u16) {
        self.terminal.backend_mut().resize(width, height);
        self.state.prepare_frame(width, height);
    }

    pub fn search(&mut self, query: &str) {
        self.state.set_search(query.to_owned());
        self.state.find_first();
    }

    pub fn key(&mut self, character: char) {
        let _ = input::handle(
            &mut self.state,
            KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE),
        );
    }

    pub fn draw(&mut self) -> &Buffer {
        self.terminal
            .draw(|frame| {
                self.state
                    .prepare_frame(frame.area().width, frame.area().height);
                render::draw(frame, &self.state, false);
            })
            .unwrap_or_else(|never| match never {});
        self.terminal.backend().buffer()
    }

    #[must_use]
    pub fn logical_rows(&self) -> usize {
        self.state.layout().len()
    }

    #[must_use]
    pub fn match_count(&self) -> usize {
        self.state.search().match_count()
    }

    #[must_use]
    pub const fn position(&self) -> usize {
        self.state.offset()
    }
}
