use gtl_models::tui_keybindings::{TuiKeybindingAction, TuiKeybindings};
use ratatui::{
    Frame,
    layout::Rect,
    text::Line,
    widgets::{
        Block, BorderType, HighlightSpacing, List, ListItem, ListState, Paragraph, Scrollbar,
        ScrollbarState, Wrap,
    },
};
use unicode_segmentation::UnicodeSegmentation as _;
use unicode_width::UnicodeWidthStr as _;

use super::{
    document::printable, help, motion::Direction, screen::Target, text_input::TextInput,
    theme::ThemeStyles,
};

/// A filterable list whose selection and scroll follow a Ratatui list with one row of padding.
pub(super) struct ListBrowser<T> {
    filter: TextInput,
    matches: Vec<T>,
    selected: Option<usize>,
    scroll: usize,
    scroll_max: usize,
    visible: Vec<(T, Rect)>,
}

impl<T> Default for ListBrowser<T> {
    fn default() -> Self {
        Self {
            filter: TextInput::default(),
            matches: Vec::new(),
            selected: None,
            scroll: 0,
            scroll_max: 0,
            visible: Vec::new(),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct BrowserGeometry {
    frame: Rect,
    inner: Rect,
    list: Rect,
}

#[derive(Clone, Copy)]
pub(super) enum Ellipsis {
    Leading,
    Trailing,
}

/// The targets one browser registers for its filter row, items, and scrollbar.
pub(super) struct BrowserTargets<T> {
    pub filter: Target,
    pub item: fn(T) -> Target,
    pub scrollbar: Target,
}

/// What a browser frame shows around its list.
pub(super) struct BrowserChrome<'a> {
    pub title: String,
    pub placeholder: &'a str,
    pub empty: &'a str,
    pub focused: bool,
    pub filter_focused: bool,
}

impl BrowserGeometry {
    pub fn new(frame: Rect) -> Self {
        let inner = Block::bordered().inner(frame);
        let list = Rect::new(
            inner.x,
            inner.y.saturating_add(1),
            inner.width.saturating_sub(1),
            inner.height.saturating_sub(1),
        );
        Self { frame, inner, list }
    }

    pub const fn area(&self) -> Rect {
        self.frame
    }

    pub const fn item_width(&self) -> u16 {
        self.list.width.saturating_sub(2)
    }

    pub fn item_rows_max(&self) -> usize {
        usize::from(self.list.height)
    }

    fn filter(&self) -> Option<Rect> {
        (self.inner.height > 0).then(|| Rect::new(self.inner.x, self.inner.y, self.inner.width, 1))
    }

    fn scrollbar(&self) -> Rect {
        Rect::new(self.list.right(), self.list.y, 1, self.list.height)
    }
}

impl<T: Copy + PartialEq> ListBrowser<T> {
    /// How many items the last prepared frame showed.
    pub fn visible_len(&self) -> usize {
        self.visible.len()
    }

    pub fn filter(&self) -> &str {
        self.filter.as_str()
    }

    pub fn matches(&self) -> &[T] {
        &self.matches
    }

    pub fn selected_item(&self) -> Option<T> {
        self.selected
            .and_then(|position| self.matches.get(position))
            .copied()
    }

    pub fn set_matches(&mut self, matches: Vec<T>) {
        self.matches = matches;
    }

    /// Returns whether the filter changed, so the caller can refilter.
    pub fn filter_push(&mut self, character: char) -> bool {
        self.filter.push(character)
    }

    pub fn filter_pop(&mut self) {
        self.filter.pop();
    }

    pub fn select_first(&mut self) {
        self.select(Some(0));
    }

    pub fn select_item(&mut self, item: Option<T>) {
        self.select(
            self.matches
                .iter()
                .position(|candidate| Some(*candidate) == item)
                .or((!self.matches.is_empty()).then_some(0)),
        );
    }

    pub fn select_step(&mut self, direction: Direction, amount: usize) {
        self.select_clamped(direction.step(self.selected.unwrap_or(0), amount));
    }

    pub fn select_ratio(&mut self, numerator: usize, denominator: usize) {
        self.select_clamped(numerator * self.matches.len().saturating_sub(1) / denominator.max(1));
    }

    pub fn clamp_selection(&mut self) {
        self.select_clamped(self.selected.unwrap_or(0));
    }

    fn select_clamped(&mut self, position: usize) {
        let count = self.matches.len();
        self.select((count > 0).then(|| position.min(count - 1)));
    }

    fn select(&mut self, position: Option<usize>) {
        self.selected = position;
        if position.is_none() {
            self.scroll = 0;
        }
    }

    pub fn prepare_rows(&mut self, geometry: &BrowserGeometry, height: impl Fn(T) -> usize) {
        self.visible.clear();
        let count = self.matches.len();
        let rows = usize::from(geometry.list.height);
        self.scroll_max = 0;
        if count == 0 || rows == 0 || geometry.filter().is_none() {
            return;
        }
        let height = |index: usize| height(self.matches[index]).clamp(1, rows);
        let start_ending_at = |last: usize| {
            let mut start = last;
            let mut used = height(last);
            while start > 0 && used + height(start - 1) <= rows {
                start -= 1;
                used += height(start);
            }
            start
        };
        self.scroll_max = start_ending_at(count - 1);
        self.scroll = self.scroll.min(self.scroll_max);
        if let Some(selected) = self.selected {
            let selected = selected.min(count - 1);
            let window = selected.saturating_sub(1)..=(selected + 1).min(count - 1);
            let padding = usize::from(window.map(height).sum::<usize>() <= rows);
            let first = selected.saturating_sub(padding);
            let last = (selected + padding).min(count - 1);
            if first < self.scroll {
                self.scroll = first;
            } else {
                self.scroll = self.scroll.max(start_ending_at(last));
            }
        }
        let mut y = geometry.list.y;
        for index in self.scroll..count {
            let height = u16::try_from(height(index)).unwrap_or(u16::MAX);
            if height > geometry.list.bottom() - y {
                break;
            }
            self.visible.push((
                self.matches[index],
                Rect::new(geometry.list.x, y, geometry.list.width, height),
            ));
            y += height;
        }
    }

    pub fn push_targets(
        &self,
        geometry: &BrowserGeometry,
        targets: &BrowserTargets<T>,
        registered: &mut Vec<(Rect, Target)>,
    ) {
        let Some(filter) = geometry.filter() else {
            return;
        };
        registered.push((filter, targets.filter));
        if self.matches.is_empty() {
            return;
        }
        registered.extend(
            self.visible
                .iter()
                .map(|(item, area)| (*area, (targets.item)(*item))),
        );
        if self.scroll_max > 0 {
            registered.push((geometry.scrollbar(), targets.scrollbar));
        }
    }
}

pub(super) fn draw<T: Copy + PartialEq>(
    frame: &mut Frame<'_>,
    theme: &ThemeStyles,
    keybindings: &TuiKeybindings,
    browser: &ListBrowser<T>,
    geometry: &BrowserGeometry,
    chrome: &BrowserChrome<'_>,
    item: impl Fn(T) -> ListItem<'static>,
) {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(if chrome.focused {
            theme.accent
        } else {
            theme.border
        })
        .title(Line::styled(chrome.title.clone(), theme.accent_bold));
    frame.render_widget(block, geometry.frame);
    let Some(filter) = geometry.filter() else {
        return;
    };
    let label = if browser.filter().is_empty() && !chrome.filter_focused {
        match help::first_key(keybindings, TuiKeybindingAction::Search) {
            Some(key) => format!(" {key} {} ", chrome.placeholder),
            None => format!(" {} ", chrome.placeholder),
        }
    } else {
        format!(
            " /{}{}",
            printable(browser.filter()),
            if chrome.filter_focused { "▏" } else { "" }
        )
    };
    frame.render_widget(Paragraph::new(label).style(theme.surface), filter);
    if browser.matches.is_empty() {
        frame.render_widget(
            Paragraph::new(chrome.empty)
                .style(theme.muted)
                .wrap(Wrap { trim: true }),
            geometry.list,
        );
        return;
    }
    let list = List::new(browser.visible.iter().map(|(row, _)| item(*row)))
        .highlight_symbol("▌ ")
        .highlight_spacing(HighlightSpacing::Always)
        .highlight_style(theme.selected);
    let mut state = ListState::default().with_selected(
        browser
            .selected
            .and_then(|selected| selected.checked_sub(browser.scroll)),
    );
    frame.render_stateful_widget(list, geometry.list, &mut state);
    let scroll_max = browser.scroll_max;
    if scroll_max == 0 {
        return;
    }
    let mut scroll = ScrollbarState::new(scroll_max + 1)
        .position(browser.scroll)
        .viewport_content_length(browser.visible.len());
    frame.render_stateful_widget(
        Scrollbar::default()
            .begin_symbol(None)
            .end_symbol(None)
            .thumb_style(theme.scrollbar)
            .track_style(theme.border),
        geometry.scrollbar(),
        &mut scroll,
    );
}

pub(super) fn fit(text: &str, width: usize, ellipsis: Ellipsis) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    let mut result = Vec::new();
    let mut used = 1;
    let graphemes = text.graphemes(true).collect::<Vec<_>>();
    let order: Box<dyn Iterator<Item = &&str>> = match ellipsis {
        Ellipsis::Leading => Box::new(graphemes.iter().rev()),
        Ellipsis::Trailing => Box::new(graphemes.iter()),
    };
    for grapheme in order {
        if used + grapheme.width() > width {
            break;
        }
        result.push(*grapheme);
        used += grapheme.width();
    }
    match ellipsis {
        Ellipsis::Leading => {
            result.reverse();
            format!("…{}", result.concat())
        }
        Ellipsis::Trailing => format!("{}…", result.concat()),
    }
}

#[cfg(test)]
mod tests {
    use ratatui::{buffer::Buffer, widgets::StatefulWidget as _};

    use super::*;

    #[test]
    fn scrolling_matches_a_ratatui_list_with_one_row_of_padding() {
        for list_height in 1..=9 {
            let geometry = BrowserGeometry::new(Rect::new(0, 0, 30, list_height + 3));
            for count in 1..=12 {
                assert_scrolls_like_ratatui(&geometry, count);
            }
        }
    }

    fn assert_scrolls_like_ratatui(geometry: &BrowserGeometry, count: usize) {
        let item = ListItem::new(vec![Line::raw("item")]);
        let list = List::new(vec![item; count]).scroll_padding(1);
        let mut browser = ListBrowser {
            matches: (0..count).collect(),
            ..ListBrowser::default()
        };
        let mut state = ListState::default();
        for selected in (0..count)
            .chain((0..count).rev())
            .chain([count / 2, 0, count - 1])
        {
            browser.select(Some(selected));
            browser.prepare_rows(geometry, |_| 1);
            state.select(Some(selected));
            *state.offset_mut() = state.offset().min(browser.scroll_max);
            (&list).render(geometry.list, &mut Buffer::empty(geometry.list), &mut state);
            assert_eq!(
                browser.scroll,
                state.offset(),
                "{} rows, {count} items, selected {selected}",
                geometry.list.height
            );
        }
    }
}
