//! Which rows the menu offers, where they sit, and how the pointer and keys move between them,
//! decided without X.

use x11rb::protocol::xproto::Keysym;

use super::super::{grab::KEYSYM_ESCAPE, session_rows::SessionColumns};
use crate::desk::{
    chrome::{BlockEdges, ChromeMetrics, PixelRect, typeface::Typesetter},
    menu::{MenuAction, MenuItem, MenuStatus, UsageReading},
    place::{ScreenRect, WindowPosition},
    usage::Utilization,
};

const WEEKLY_SUFFIX: &str = "wk";
const FIVE_HOUR_SUFFIX: &str = "5h";
const SEPARATOR: &str = "|";
/// Stands in the 5-hour column for a window the service has not reported.
const FIVE_HOUR_MISSING: &str = "–";
const KEYSYM_UP: Keysym = 0xff52;
const KEYSYM_DOWN: Keysym = 0xff54;
const KEYSYM_HOME: Keysym = 0xff50;
const KEYSYM_END: Keysym = 0xff57;
const KEYSYM_TAB: Keysym = 0xff09;
const KEYSYM_RETURN: Keysym = 0xff0d;
const KEYSYM_KEYPAD_ENTER: Keysym = 0xff8d;
const KEYSYM_SPACE: Keysym = 0x20;

/// The menu's lengths at one shared size, in whole pixels, which Clawd's card shares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in super::super) struct MenuMetrics {
    pub(in super::super) chrome: ChromeMetrics,
    pub(in super::super) advance_px: usize,
    pub(in super::super) row_height_px: usize,
    /// Space between the status strip and the first row, and below the last, so a highlighted
    /// row never reaches the block's base.
    pub(in super::super) inset_y_px: usize,
    /// Space above and below the status strip's lines, inside its well.
    pub(in super::super) strip_inset_y_px: usize,
    rule_block_px: usize,
    pub(in super::super) padding_x_px: usize,
    pub(in super::super) marker_px: usize,
}

impl MenuMetrics {
    pub(in super::super) fn new(chrome: ChromeMetrics, typesetter: &Typesetter) -> Self {
        let advance_px = typesetter.width_px(" ");
        let half_pixel_px = chrome.pixel_px / 2;
        Self {
            chrome,
            advance_px,
            row_height_px: chrome.line_height_px + chrome.pixel_px,
            inset_y_px: chrome.pixel_px - chrome.hairline_px,
            strip_inset_y_px: chrome.pixel_px,
            rule_block_px: 2 * half_pixel_px + chrome.hairline_px,
            padding_x_px: 2 * chrome.pixel_px,
            marker_px: 2 * chrome.hairline_px,
        }
    }

    /// The narrowest row that shows `item` whole, edge to edge inside the block, with session
    /// rows in `session_columns`.
    fn item_width_px(
        &self,
        item: &MenuItem,
        typesetter: &Typesetter,
        session_columns: SessionColumns,
    ) -> usize {
        let content_px = match item {
            MenuItem::Session(_) => session_columns.width_px(),
            MenuItem::Action { label, .. } => typesetter.width_px(label),
            MenuItem::Switch { label, is_on, .. } => {
                typesetter.width_px(label)
                    + 2 * self.advance_px
                    + typesetter.width_px(switch_state_label(*is_on))
            }
        };
        2 * self.padding_x_px + content_px
    }
}

/// What a visibility row says at its right about the window it switches.
pub(super) fn switch_state_label(is_on: bool) -> &'static str {
    if is_on { "shown" } else { "hidden" }
}

/// How a piece of the status strip reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StripTone {
    /// What a line is about: sessions, or an account.
    Label,
    Asking,
    Done,
    /// Nothing waiting, or why a week has no percentage.
    Quiet,
    Percent,
    NearlySpent,
    /// The words after a percentage.
    Suffix,
}

/// A piece of the status strip's text, placed in window pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StripText {
    pub(super) left_px: usize,
    pub(super) top_px: usize,
    pub(super) text: String,
    pub(super) tone: StripTone,
}

/// One line of the status strip before it is placed: its label while the strip names its
/// accounts, and what follows it, with the spaces after each piece.
struct StripLine {
    label: Option<String>,
    pieces: Vec<(String, StripTone, usize)>,
}

/// The strip's lines: what the sessions want, then each account's week and 5-hour window, as
/// `93% wk | 41% 5h` with both columns aligned across accounts. Only several accounts
/// need labels; a lone account's week and the sessions read on their own, which keeps its
/// messages from widening the menu past what they say.
fn strip_lines(status: &MenuStatus) -> Vec<StripLine> {
    let is_labeled = status.readings.iter().any(|week| week.name.is_some());
    let counts = [
        (status.waiting.len(), "asking", StripTone::Asking),
        (status.done_count, "done", StripTone::Done),
    ];
    let mut session_pieces: Vec<(String, StripTone, usize)> = counts
        .into_iter()
        .filter(|(count, _, _)| *count > 0)
        .map(|(count, word, tone)| (format!("{count} {word}"), tone, 2))
        .collect();
    if session_pieces.is_empty() {
        let nothing_waiting = if is_labeled {
            "none waiting"
        } else {
            "No sessions waiting"
        };
        session_pieces.push((nothing_waiting.to_owned(), StripTone::Quiet, 0));
    }
    let figures = || {
        status
            .readings
            .iter()
            .filter_map(|account| match account.reading {
                UsageReading::Used { weekly, five_hour } => Some((weekly, five_hour)),
                UsageReading::Unavailable(_) => None,
            })
    };
    let five_hour_label = |five_hour: Option<Utilization>| {
        five_hour.map_or_else(|| FIVE_HOUR_MISSING.to_owned(), Utilization::label)
    };
    let weekly_chars = figures()
        .map(|(weekly, _)| weekly.label().chars().count())
        .max()
        .unwrap_or_default();
    let five_hour_chars = figures()
        .map(|(_, five_hour)| five_hour_label(five_hour).chars().count())
        .max()
        .unwrap_or_default();
    let readings = status.readings.iter().map(|account| {
        let pieces = match account.reading {
            UsageReading::Used { weekly, five_hour } => vec![
                (
                    format!("{:>weekly_chars$}", weekly.label()),
                    percent_tone(Some(weekly)),
                    1,
                ),
                (WEEKLY_SUFFIX.to_owned(), StripTone::Suffix, 1),
                (SEPARATOR.to_owned(), StripTone::Suffix, 1),
                (
                    format!("{:>five_hour_chars$}", five_hour_label(five_hour)),
                    percent_tone(five_hour),
                    1,
                ),
                (FIVE_HOUR_SUFFIX.to_owned(), StripTone::Suffix, 0),
            ],
            UsageReading::Unavailable(message) => {
                vec![(message.to_owned(), StripTone::Quiet, 0)]
            }
        };
        StripLine {
            label: account.name.as_ref().map(|name| name.as_str().to_owned()),
            pieces,
        }
    });
    std::iter::once(StripLine {
        label: is_labeled.then(|| "sessions".to_owned()),
        pieces: session_pieces,
    })
    .chain(readings)
    .collect()
}

/// A share used in the strip: pink once nearly spent, quiet while unreported.
fn percent_tone(used: Option<Utilization>) -> StripTone {
    match used {
        Some(used) if used.is_nearly_spent() => StripTone::NearlySpent,
        Some(_) => StripTone::Percent,
        None => StripTone::Quiet,
    }
}

/// Where every piece of the menu sits in its window: the status strip on top, then each row, with
/// a rule between groups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MenuLayout {
    pub(super) width_px: usize,
    pub(super) height_px: usize,
    pub(super) strip: PixelRect,
    pub(super) strip_texts: Vec<StripText>,
    pub(super) rows: Vec<PixelRect>,
    pub(super) rules: Vec<PixelRect>,
    pub(super) session_columns: SessionColumns,
}

pub(super) fn layout_menu(
    status: &MenuStatus,
    groups: &[Vec<MenuItem>],
    metrics: &MenuMetrics,
    typesetter: &Typesetter,
) -> MenuLayout {
    let border_px = metrics.chrome.hairline_px;
    let line_height_px = metrics.chrome.line_height_px;
    let edges = BlockEdges::at(&metrics.chrome);
    let lines = strip_lines(status);
    let label_column_px = lines
        .iter()
        .filter_map(|line| line.label.as_deref())
        .map(|label| typesetter.width_px(label) + 2 * metrics.advance_px)
        .max()
        .unwrap_or_default();
    let line_width_px = |line: &StripLine| {
        line.pieces
            .iter()
            .map(|(text, _, spaces)| typesetter.width_px(text) + spaces * metrics.advance_px)
            .sum::<usize>()
    };
    let strip_width_px = lines.iter().map(line_width_px).max().unwrap_or_default()
        + label_column_px
        + 2 * metrics.padding_x_px;
    let session_columns = SessionColumns::measure(
        groups.iter().flatten().filter_map(|item| match item {
            MenuItem::Session(row) => Some(row),
            MenuItem::Action { .. } | MenuItem::Switch { .. } => None,
        }),
        typesetter,
    );
    let inner_width_px = groups
        .iter()
        .flatten()
        .map(|item| metrics.item_width_px(item, typesetter, session_columns))
        .chain([strip_width_px])
        .max()
        .unwrap_or_default();
    let strip = PixelRect {
        left_px: edges.side_px,
        top_px: edges.lip_px,
        width_px: inner_width_px,
        height_px: 2 * metrics.strip_inset_y_px + lines.len() * line_height_px,
    };
    let text_left_px = strip.left_px + metrics.padding_x_px;
    let mut strip_texts = Vec::new();
    for (index, line) in lines.into_iter().enumerate() {
        let top_px = strip.top_px + metrics.strip_inset_y_px + index * line_height_px;
        let mut left_px = text_left_px + label_column_px;
        if let Some(label) = line.label {
            strip_texts.push(StripText {
                left_px: text_left_px,
                top_px,
                text: label,
                tone: StripTone::Label,
            });
        }
        for (text, tone, spaces) in line.pieces {
            let width_px = typesetter.width_px(&text);
            strip_texts.push(StripText {
                left_px,
                top_px,
                text,
                tone,
            });
            left_px += width_px + spaces * metrics.advance_px;
        }
    }
    let mut rows = Vec::new();
    let mut rules = Vec::new();
    let mut top_px = strip.bottom_px() + metrics.inset_y_px;
    for (index, group) in groups.iter().enumerate() {
        if index > 0 {
            rules.push(PixelRect {
                left_px: edges.side_px,
                top_px: top_px + (metrics.rule_block_px - border_px) / 2,
                width_px: inner_width_px,
                height_px: border_px,
            });
            top_px += metrics.rule_block_px;
        }
        for _ in group {
            rows.push(PixelRect {
                left_px: edges.side_px,
                top_px,
                width_px: inner_width_px,
                height_px: metrics.row_height_px,
            });
            top_px += metrics.row_height_px;
        }
    }
    MenuLayout {
        width_px: inner_width_px + edges.side_px,
        height_px: top_px + metrics.inset_y_px + edges.base_px,
        strip,
        strip_texts,
        rows,
        rules,
        session_columns,
    }
}

impl MenuLayout {
    /// The row under a point of the menu, if any.
    pub(super) fn row_at(&self, point: (usize, usize)) -> Option<usize> {
        self.rows.iter().position(|row| row.contains(point))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MenuKey {
    Up,
    Down,
    First,
    Last,
    Activate,
    Close,
}

impl MenuKey {
    pub(super) fn from_keysym(keysym: Keysym) -> Option<Self> {
        match keysym {
            KEYSYM_UP => Some(Self::Up),
            KEYSYM_DOWN | KEYSYM_TAB => Some(Self::Down),
            KEYSYM_HOME => Some(Self::First),
            KEYSYM_END => Some(Self::Last),
            KEYSYM_RETURN | KEYSYM_KEYPAD_ENTER | KEYSYM_SPACE => Some(Self::Activate),
            KEYSYM_ESCAPE => Some(Self::Close),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(in super::super) enum MenuOutcome {
    Open,
    Close(Option<MenuAction>),
}

/// The menu's rows and which one the pointer or keyboard is on.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct MenuState {
    pub(super) items: Vec<MenuItem>,
    pub(super) focused_row: Option<usize>,
}

impl MenuState {
    pub(super) fn new(groups: &[Vec<MenuItem>]) -> Self {
        Self {
            items: groups.iter().flatten().cloned().collect(),
            focused_row: None,
        }
    }

    /// Moves the focus to the row the pointer is over; returns whether it moved.
    pub(super) fn hover(&mut self, row: usize) -> bool {
        let before = self.focused_row;
        self.focused_row = Some(row);
        before != self.focused_row
    }

    pub(super) fn key(&mut self, key: MenuKey) -> MenuOutcome {
        let count = self.items.len();
        match key {
            MenuKey::Close => return MenuOutcome::Close(None),
            MenuKey::Activate => {
                return self
                    .focused_row
                    .map_or(MenuOutcome::Open, |row| self.activate(row));
            }
            MenuKey::Up => {
                self.focused_row = Some(
                    self.focused_row
                        .map_or(count - 1, |row| (row + count - 1) % count),
                );
            }
            MenuKey::Down => {
                self.focused_row = Some(self.focused_row.map_or(0, |row| (row + 1) % count));
            }
            MenuKey::First => self.focused_row = Some(0),
            MenuKey::Last => self.focused_row = Some(count - 1),
        }
        MenuOutcome::Open
    }

    pub(super) fn activate(&self, row: usize) -> MenuOutcome {
        let action = match self.items.get(row) {
            Some(MenuItem::Session(row)) => MenuAction::OpenSession(row.session.clone()),
            Some(MenuItem::Action { action, .. } | MenuItem::Switch { action, .. }) => {
                action.clone()
            }
            None => return MenuOutcome::Open,
        };
        MenuOutcome::Close(Some(action))
    }
}

/// Where the menu opens: at the pointer, shifted to stay inside the monitor.
pub(super) fn menu_position(
    pointer: (i32, i32),
    monitor: ScreenRect,
    (width_px, height_px): (u16, u16),
) -> WindowPosition {
    let clamp = |coordinate: i32, origin: i32, extent: u32, size: u16| {
        let end = i64::from(origin) + i64::from(extent) - i64::from(size);
        i32::try_from(i64::from(coordinate).clamp(i64::from(origin), end.max(i64::from(origin))))
            .unwrap_or(origin)
    };
    WindowPosition {
        x: clamp(pointer.0, monitor.x, monitor.width, width_px),
        y: clamp(pointer.1, monitor.y, monitor.height, height_px),
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{HostSession, RemoteHost, SessionName};
    use mimux_wire::pet::Scale;

    use super::*;
    use crate::{
        accounts::AccountName,
        desk::{
            menu::{AccountReading, MenuSettings},
            usage::Utilization,
            waiting::WaitingRow,
        },
    };

    /// A row for each waiting session in `names`, the second on another host and in a project.
    fn waiting(names: &[&str]) -> Vec<WaitingRow> {
        names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let session = SessionName::try_new((*name).to_owned()).unwrap();
                let is_remote = index == 1;
                WaitingRow {
                    session: if is_remote {
                        HostSession::remote(RemoteHost::try_new("gus".to_owned()).unwrap(), session)
                    } else {
                        HostSession::local(session)
                    },
                    name: (*name).to_owned(),
                    project: is_remote.then(|| "Greenhouse".to_owned()),
                    host: is_remote.then(|| "gus".to_owned()),
                }
            })
            .collect()
    }

    fn pet_rows(waiting_names: &[&str]) -> Vec<Vec<MenuItem>> {
        MenuSettings {
            is_pet_visible: true,
            is_usage_visible: true,
            scale: Scale::One,
        }
        .groups(&waiting(waiting_names))
    }

    fn week(name: Option<&str>, reading: UsageReading) -> AccountReading {
        AccountReading {
            name: name.and_then(AccountName::parse),
            reading,
        }
    }

    fn used(weekly: f32, five_hour: Option<f32>) -> UsageReading {
        UsageReading::Used {
            weekly: Utilization::try_from(weekly).unwrap(),
            five_hour: five_hour.map(|percent| Utilization::try_from(percent).unwrap()),
        }
    }

    /// Nobody waiting, and one account, unnamed.
    fn quiet_status() -> MenuStatus {
        MenuStatus {
            waiting: Vec::new(),
            done_count: 0,
            readings: vec![week(None, used(62.0, Some(28.0)))],
        }
    }

    fn busy_status() -> MenuStatus {
        MenuStatus {
            waiting: waiting(&["orchard"]),
            done_count: 2,
            readings: vec![
                week(Some("main"), used(93.0, Some(41.0))),
                week(
                    Some("alt"),
                    UsageReading::Unavailable("Open Claude Code to sign in"),
                ),
            ],
        }
    }

    fn layout_with(
        scale: Scale,
        status: &MenuStatus,
        groups: &[Vec<MenuItem>],
    ) -> (MenuLayout, MenuMetrics) {
        let chrome = ChromeMetrics::at(scale);
        let typesetter = Typesetter::new(chrome.text_size_px);
        let metrics = MenuMetrics::new(chrome, &typesetter);
        (layout_menu(status, groups, &metrics, &typesetter), metrics)
    }

    fn layout_at(scale: Scale, groups: &[Vec<MenuItem>]) -> (MenuLayout, MenuMetrics) {
        layout_with(scale, &quiet_status(), groups)
    }

    fn strip_text<'a>(layout: &'a MenuLayout, text: &str) -> &'a StripText {
        layout
            .strip_texts
            .iter()
            .find(|placed| placed.text == text)
            .unwrap()
    }

    #[test]
    fn the_strip_counts_waiting_sessions_and_reads_each_accounts_week() {
        let (layout, metrics) = layout_with(Scale::One, &busy_status(), &pet_rows(&[]));
        let line_height_px = metrics.chrome.line_height_px;

        assert_eq!(strip_text(&layout, "1 asking").tone, StripTone::Asking);
        assert_eq!(strip_text(&layout, "2 done").tone, StripTone::Done);
        assert_eq!(strip_text(&layout, "93%").tone, StripTone::NearlySpent);
        assert_eq!(strip_text(&layout, "wk").tone, StripTone::Suffix);
        assert_eq!(strip_text(&layout, "41%").tone, StripTone::Percent);
        assert!(strip_text(&layout, "41%").left_px > strip_text(&layout, "|").left_px);
        assert_eq!(
            strip_text(&layout, "Open Claude Code to sign in").tone,
            StripTone::Quiet
        );
        let sessions = strip_text(&layout, "sessions");
        let main = strip_text(&layout, "main");
        let alt = strip_text(&layout, "alt");
        assert_eq!(
            [main.top_px, alt.top_px],
            [
                sessions.top_px + line_height_px,
                sessions.top_px + 2 * line_height_px
            ]
        );
        assert_eq!(main.left_px, sessions.left_px);
        let value_left_px = strip_text(&layout, "1 asking").left_px;
        assert_eq!(strip_text(&layout, "93%").left_px, value_left_px);
        assert_eq!(
            strip_text(&layout, "Open Claude Code to sign in").left_px,
            value_left_px
        );
        assert!(strip_text(&layout, "2 done").left_px > value_left_px);
    }

    #[test]
    fn each_accounts_week_and_five_hours_line_up_in_columns() {
        let status = MenuStatus {
            waiting: Vec::new(),
            done_count: 0,
            readings: vec![
                week(Some("main"), used(93.0, Some(100.0))),
                week(Some("alt"), used(5.0, None)),
            ],
        };
        let (layout, _) = layout_with(Scale::One, &status, &pet_rows(&[]));
        let tops = [
            strip_text(&layout, "main").top_px,
            strip_text(&layout, "alt").top_px,
        ];
        let on_line = |top_px: usize, text: &str| {
            layout
                .strip_texts
                .iter()
                .find(|placed| placed.top_px == top_px && placed.text == text)
                .unwrap()
                .left_px
        };

        assert_eq!(on_line(tops[0], "wk"), on_line(tops[1], "wk"));
        assert_eq!(on_line(tops[0], "5h"), on_line(tops[1], "5h"));
        assert_eq!(strip_text(&layout, " 5%").tone, StripTone::Percent);
        assert_eq!(strip_text(&layout, "100%").tone, StripTone::NearlySpent);
        assert_eq!(strip_text(&layout, "   –").tone, StripTone::Quiet);
    }

    #[test]
    fn a_quiet_strip_for_a_lone_account_reads_without_labels() {
        let (layout, metrics) = layout_at(Scale::One, &pet_rows(&[]));
        let texts: Vec<(&str, StripTone)> = layout
            .strip_texts
            .iter()
            .map(|placed| (placed.text.as_str(), placed.tone))
            .collect();

        assert_eq!(
            texts,
            [
                ("No sessions waiting", StripTone::Quiet),
                ("62%", StripTone::Percent),
                ("wk", StripTone::Suffix),
                ("|", StripTone::Suffix),
                ("28%", StripTone::Percent),
                ("5h", StripTone::Suffix),
            ]
        );
        assert_eq!(
            strip_text(&layout, "62%").left_px,
            layout.strip.left_px + metrics.padding_x_px
        );
    }

    #[test]
    fn the_strip_sits_atop_the_rows_and_widens_the_menu_to_fit() {
        let rows = pet_rows(&[]);
        for scale in Scale::ALL {
            let chrome = ChromeMetrics::at(scale);
            let typesetter = Typesetter::new(chrome.text_size_px);
            let metrics = MenuMetrics::new(chrome, &typesetter);
            let layout = layout_menu(&busy_status(), &rows, &metrics, &typesetter);
            let edges = BlockEdges::at(&chrome);

            assert_eq!(layout.strip.top_px, edges.lip_px, "{scale:?}");
            assert_eq!(
                layout.strip.width_px + edges.side_px,
                layout.width_px,
                "{scale:?}"
            );
            assert_eq!(
                layout.rows[0].top_px,
                layout.strip.bottom_px() + metrics.inset_y_px,
                "{scale:?}"
            );
            assert_eq!(layout.row_at(center(layout.strip)), None, "{scale:?}");
            for placed in &layout.strip_texts {
                assert!(
                    placed.left_px + typesetter.width_px(&placed.text) + metrics.padding_x_px
                        <= layout.strip.right_px()
                        && placed.top_px + chrome.line_height_px <= layout.strip.bottom_px(),
                    "{scale:?}: {:?} leaves the strip",
                    placed.text
                );
            }
        }
    }

    fn center(rect: PixelRect) -> (usize, usize) {
        (
            rect.left_px + rect.width_px / 2,
            rect.top_px + rect.height_px / 2,
        )
    }

    #[test]
    fn rows_stack_in_groups_with_a_rule_between_groups() {
        let (layout, metrics) = layout_at(Scale::One, &pet_rows(&["orchard"]));
        assert_eq!(layout.rows.len(), 7);
        assert_eq!(layout.rules.len(), 3);
        let first = layout.rows[0];
        let edges = BlockEdges::at(&metrics.chrome);
        assert_eq!(first.top_px, layout.strip.bottom_px() + metrics.inset_y_px);
        assert_eq!(
            layout.rows[1].top_px,
            first.bottom_px() + metrics.rule_block_px
        );
        assert_eq!(
            layout.height_px,
            layout.rows[6].bottom_px() + metrics.inset_y_px + edges.base_px
        );
        assert!(layout.rules.iter().all(|rule| rule.height_px == 1));
        assert!(
            layout
                .rows
                .iter()
                .all(|row| row.width_px + edges.side_px == layout.width_px)
        );
    }

    /// Each row's centre finds the row, rows stay apart and clear of the block's edges, and
    /// rules and padding find nothing.
    #[test]
    fn every_size_lays_out_separate_rows_the_pointer_finds() -> anyhow::Result<()> {
        let groups = pet_rows(&["orchard", "a-very-long-project-name"]);
        for scale in Scale::ALL {
            let (layout, metrics) = layout_at(scale, &groups);
            u16::try_from(layout.width_px)?;
            u16::try_from(layout.height_px)?;
            let edges = BlockEdges::at(&metrics.chrome);
            for (row, rect) in layout.rows.iter().enumerate() {
                assert_eq!(layout.row_at(center(*rect)), Some(row), "{scale:?}");
                assert!(
                    rect.left_px >= edges.side_px
                        && rect.top_px >= edges.lip_px
                        && rect.bottom_px() + edges.base_px <= layout.height_px,
                    "{scale:?}: row {row} reaches the block's edges"
                );
            }
            assert!(
                layout
                    .rows
                    .windows(2)
                    .all(|pair| pair[0].bottom_px() <= pair[1].top_px),
                "{scale:?}: rows overlap"
            );
            assert!(
                layout
                    .rules
                    .iter()
                    .all(|rule| layout.row_at(center(*rule)).is_none()),
                "{scale:?}: a rule is a target"
            );
            assert_eq!(layout.row_at((5, 1)), None);
        }
        Ok(())
    }

    #[test]
    fn keys_cycle_through_rows_and_activate_the_focused_one() {
        let mut state = MenuState::new(&pet_rows(&["orchard"]));
        assert!(matches!(state.key(MenuKey::Activate), MenuOutcome::Open));
        state.key(MenuKey::Up);
        assert!(matches!(
            state.key(MenuKey::Activate),
            MenuOutcome::Close(Some(MenuAction::Quit))
        ));
        state.key(MenuKey::Down);
        assert!(matches!(
            state.key(MenuKey::Activate),
            MenuOutcome::Close(Some(MenuAction::OpenSession(session)))
                if session.key() == "orchard"
        ));
        state.key(MenuKey::Down);
        state.key(MenuKey::Down);
        assert!(matches!(
            state.key(MenuKey::Activate),
            MenuOutcome::Close(Some(MenuAction::OpenSettings))
        ));
        state.key(MenuKey::Down);
        assert!(matches!(
            state.key(MenuKey::Activate),
            MenuOutcome::Close(Some(MenuAction::SetBothVisible(false)))
        ));
        state.key(MenuKey::Down);
        assert!(matches!(
            state.key(MenuKey::Activate),
            MenuOutcome::Close(Some(MenuAction::SetPetVisible(false)))
        ));
        assert!(matches!(
            state.key(MenuKey::Close),
            MenuOutcome::Close(None)
        ));
    }

    #[test]
    fn keys_reach_each_waiting_session_and_open_it() {
        let mut state = MenuState::new(&pet_rows(&["orchard", "garden"]));

        state.key(MenuKey::First);
        state.key(MenuKey::Down);
        assert!(matches!(
            state.key(MenuKey::Activate),
            MenuOutcome::Close(Some(MenuAction::OpenSession(session)))
                if session.key() == "gus:garden"
        ));
        state.key(MenuKey::Down);
        assert!(matches!(
            state.key(MenuKey::Activate),
            MenuOutcome::Close(Some(MenuAction::OpenSessions))
        ));
    }

    #[test]
    fn session_rows_widen_the_menu_to_fit_their_columns() {
        let chrome = ChromeMetrics::at(Scale::One);
        let typesetter = Typesetter::new(chrome.text_size_px);
        let rows = waiting(&["orchard", "a-very-long-session"]);
        let (layout, metrics) =
            layout_at(Scale::One, &pet_rows(&["orchard", "a-very-long-session"]));
        let columns = SessionColumns::measure(&rows, &typesetter);

        assert_eq!(layout.session_columns, columns);
        assert!(
            layout.rows[0].width_px >= columns.width_px() + 2 * metrics.padding_x_px,
            "the host column ends inside the row"
        );
    }

    #[test]
    fn hovering_a_row_focuses_it_once() {
        let mut state = MenuState::new(&pet_rows(&[]));

        assert!(state.hover(3));
        assert!(!state.hover(3));
        assert!(matches!(
            state.activate(3),
            MenuOutcome::Close(Some(MenuAction::SetPetVisible(false)))
        ));
    }

    #[test]
    fn menu_stays_inside_the_monitor_at_its_bottom_right_corner() {
        let monitor = ScreenRect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
        };
        assert_eq!(
            menu_position((-1, 1079), monitor, (216, 272)),
            WindowPosition { x: -216, y: 808 }
        );
        assert_eq!(
            menu_position((-1800, 100), monitor, (216, 272)),
            WindowPosition { x: -1800, y: 100 }
        );
    }
}
