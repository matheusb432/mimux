use std::{path::Path, sync::PoisonError};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use pwf_models::settings::task_group_color;
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Constraint, Layout, Position, Rect},
    style::{Color, Style, Stylize as _},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, List, ListItem, ListState, Paragraph, Wrap},
};
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use crate::{
    app::{
        App, BlockerPicker, CompactPane, Dialog, FeedState, MouseAction, ProjectPurpose, RowTap,
    },
    browser::{Browser, KindFilter, ListRow, ListRowKind, ProjectScope, Record, SearchMode},
    draft::{DraftKind, FieldKind, TIERS, TaskAction, TierField},
    group_picker::{GroupChoice, GroupPicker},
    keymap::{Chord, KeyAction, Keymap, Navigation},
    nvim_editor::NvimScreen,
};

mod grouping_review;
mod markdown;
pub(crate) mod session_dispatcher;

use markdown::BodyLayout;

const COLOR_ACCENT: Color = Color::Rgb(0xe8, 0x73, 0x0c);
const COLOR_ACCENT_TEXT: Color = Color::Rgb(0x1f, 0x24, 0x30);
const COLOR_EMPHASIS: Color = Color::Rgb(0xff, 0xcc, 0x66);
const COLOR_FOCUSED_ROW: Color = Color::Rgb(0x2d, 0x33, 0x47);
const COLOR_ALERT: Color = Color::Rgb(0xf2, 0x87, 0x79);
const COLOR_MUTED: Color = Color::Rgb(0x70, 0x7a, 0x8c);
const COLOR_RULE: Color = Color::Rgb(0x3e, 0x45, 0x52);

/// Terminals up to this width show the record list or the preview, one at a time.
const COMPACT_WIDTH_MAX: u16 = 71;
/// Narrower terminals stack the record list above the preview.
const SIDE_BY_SIDE_WIDTH_MIN: u16 = 100;
const COMPACT_TITLE_ROWS_MAX: usize = 3;
/// The compact list's identifier column, including the space before the title.
const COMPACT_ID_WIDTH: usize = 9;
const LIST_WIDTH_PERCENT: u32 = 42;
const LIST_WIDTH_MAX: u16 = 64;
const STACKED_LIST_HEIGHT_MIN: u16 = 5;
/// Narrower title rows drop their hanging indent.
const TITLE_HANGING_WIDTH_MIN: usize = 10;
const TITLE_ROWS_MAX: usize = 2;
const DIAGNOSTIC_ROWS_MAX: usize = 2;
const SEARCH_INPUT_WIDTH_MIN: usize = 12;
const GAP: &str = "  ";
const FACT_GAP: &str = "   ";

/// Guide rows for keys the keymap does not own.
const HELP_BROWSE_FIXED: &[(&str, &str)] = &[
    ("esc", "Cancel a running read, or clear the search"),
    ("ctrl-c", "Quit; running writes finish first"),
    ("wheel", "Scroll records or Markdown under the pointer"),
    (
        "click",
        "Select a record, or open it when compact; right-click a task for actions",
    ),
];

const HELP_OTHER: &[&str] = &[
    "DRAFTS",
    "Tab/Shift-Tab Change field",
    "Ctrl-s        Save through pwf-server",
    "←/→           Choose priority/effort; Delete selects none",
    "0–4           In a tier picker: none · low · medium · high · highest; save",
    "Enter         Newline in body; open selector in blocker field",
    "F5            Inspect saved state after a failed write; keep your input",
    "Esc           Return; unsaved changes ask before discarding",
    "",
    "INLINE EDITOR",
    "nvim runs with your configuration and receives every key, paste, and click",
    "Ctrl-q        In normal mode, save changes and return",
    ":q!           Discard unsaved changes and return",
    "",
    "GROUPING PROPOSALS",
    "Space         Accept or reject the selected proposal; all start accepted",
    "Ctrl-s        Confirm, then apply the accepted proposals together; Esc discards them",
    "",
    "BLOCKERS AND CONFIRMATIONS",
    "Type to search all projects; ↑/↓ move; Space marks; Enter applies",
    "Ctrl-u clears blockers; Esc keeps the previous blocker field",
    "Confirmations default to No. Left/right, Tab, or y/n choose; Enter answers; Esc cancels",
    "Server confirmations expire after 25 seconds; up/down scroll their details",
    "",
    "Configure the BROWSE keys in pwf/keys.toml beside client.toml.",
];

/// The keyboard guide, with the configured keys first.
fn help_text(keymap: &Keymap) -> String {
    let rows = keymap.guide_rows();
    let fixed = HELP_BROWSE_FIXED
        .iter()
        .map(|(keys, description)| ((*keys).to_string(), *description));
    let rows: Vec<_> = rows.into_iter().chain(fixed).collect();
    let keys_width = rows.iter().map(|(keys, _)| keys.width()).max().unwrap_or(0);
    let mut lines = vec!["BROWSE".to_string()];
    lines.extend(rows.iter().map(|(keys, description)| {
        let padding = " ".repeat(keys_width - keys.width() + 2);
        format!("{keys}{padding}{description}")
    }));
    lines.push(String::new());
    lines.extend(HELP_OTHER.iter().map(|line| (*line).to_string()));
    lines.join("\n")
}

/// The current record's laid-out Markdown body.
pub(super) struct PreviewBody {
    key: PreviewBodyKey,
    layout: BodyLayout,
}

#[derive(PartialEq, Eq)]
struct PreviewBodyKey {
    records_generation: u64,
    record_index: usize,
    width: u16,
    body_address: usize,
    body_length: usize,
}

/// How the main area holds the record list and the preview, chosen by terminal width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PaneArrangement {
    /// The list or the preview fills the main area.
    Compact,
    Stacked,
    SideBySide,
}

impl PaneArrangement {
    fn from_width(width: u16) -> Self {
        if width <= COMPACT_WIDTH_MAX {
            Self::Compact
        } else if width < SIDE_BY_SIDE_WIDTH_MIN {
            Self::Stacked
        } else {
            Self::SideBySide
        }
    }

    /// Dialogs and forms take the whole width of a compact main area.
    fn popup_width_percent(self, percent: u16) -> u16 {
        match self {
            Self::Compact => 100,
            Self::Stacked | Self::SideBySide => percent,
        }
    }
}

enum Divider {
    Hidden,
    Vertical(Rect),
    Horizontal(Rect),
}

struct Panes {
    list: Option<Rect>,
    divider: Divider,
    content: Option<Rect>,
    /// Where the inline editor appears, which sizes the resident instance even while hidden.
    editor: Rect,
}

impl Panes {
    fn new(main: Rect, app: &App) -> Self {
        let whole = |list| Self {
            list,
            divider: Divider::Hidden,
            content: list.is_none().then_some(main),
            editor: main,
        };
        match app.arrangement {
            PaneArrangement::Compact => {
                return whole(
                    (app.inline_edit.is_none() && app.compact_pane == CompactPane::List)
                        .then_some(main),
                );
            }
            PaneArrangement::Stacked | PaneArrangement::SideBySide if app.records_hidden => {
                return whole(None);
            }
            PaneArrangement::Stacked => {}
            PaneArrangement::SideBySide => {
                let list_width = u16::try_from(u32::from(main.width) * LIST_WIDTH_PERCENT / 100)
                    .unwrap_or(LIST_WIDTH_MAX)
                    .min(LIST_WIDTH_MAX);
                let [list, divider, content] = Layout::horizontal([
                    Constraint::Length(list_width),
                    Constraint::Length(1),
                    Constraint::Min(0),
                ])
                .areas(main);
                return Self {
                    list: Some(list),
                    divider: Divider::Vertical(divider),
                    content: Some(content),
                    editor: content,
                };
            }
        }
        let rows_per_record = if app.browser.content_search_active() {
            2
        } else {
            1
        };
        let list_height = u16::try_from(app.browser.visible.len() * rows_per_record)
            .unwrap_or(u16::MAX)
            .max(2)
            .min((main.height / 3).max(STACKED_LIST_HEIGHT_MIN))
            .min(main.height.saturating_sub(2));
        let [list, divider, content] = Layout::vertical([
            Constraint::Length(list_height),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .areas(main);
        Self {
            list: Some(list),
            divider: Divider::Horizontal(divider),
            content: Some(content),
            editor: content,
        }
    }
}

pub(super) fn render(frame: &mut Frame, app: &mut App) {
    app.mouse_targets.clear();
    let [header, main, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    app.arrangement = PaneArrangement::from_width(main.width);
    render_header(frame, header, app);
    let panes = Panes::new(main, app);
    let selected_row = panes.list.and_then(|list| render_records(frame, list, app));
    render_divider(
        frame.buffer_mut(),
        &panes.divider,
        selected_row,
        app.inline_edit.is_some(),
    );
    app.editor_area = panes.editor;
    if let Some(content) = panes.content {
        render_content(frame, content, app);
    }
    render_footer(frame, footer, app);
    if app.draft.is_some() {
        app.mouse_targets.clear();
        render_draft(frame, main, app);
    }
    if matches!(app.dialog, Some(Dialog::Grouping(_))) {
        app.mouse_targets.clear();
        grouping_review::render(frame, main, app);
    } else if let Some(dialog) = &mut app.dialog {
        app.mouse_targets.clear();
        render_dialog(
            frame,
            main,
            app.arrangement,
            dialog,
            &app.browser.projects,
            &app.keymap,
            &mut app.mouse_targets,
        );
    }
    if app.confirmation.is_some() {
        app.mouse_targets.clear();
        render_confirmation(frame, main, app);
    }
    if app.notice.details.is_some() {
        app.mouse_targets.clear();
        render_notice_details(frame, main, app);
    }
}

/// Scope and filters on the left; pending work, the edited record, or counts and the change
/// feed on the right.
fn render_header(frame: &mut Frame, area: Rect, app: &mut App) {
    let status = header_status(app, area.width);
    let status_width = u16::try_from(status.width())
        .unwrap_or(u16::MAX)
        .min(area.width);
    frame.render_widget(
        Paragraph::new(status),
        Rect::new(area.right() - status_width, area.y, status_width, 1),
    );
    let filters_area = Rect::new(
        area.x,
        area.y,
        area.width.saturating_sub(status_width + 2),
        1,
    );
    if app.inline_edit.is_none() && app.compact_pane_shown() == Some(CompactPane::Details) {
        render_details_header(frame, filters_area, app);
        return;
    }
    let browser = &app.browser;
    let query = browser.query.lines().join(" ");
    let mut search = Vec::new();
    if browser.searching || !query.is_empty() {
        if browser.search_mode == SearchMode::Contents {
            search.push("contents ".fg(COLOR_MUTED));
        }
        search.push("/ ".fg(COLOR_ACCENT).bold());
    }
    if !browser.searching && !query.is_empty() {
        search.push(Span::raw(clean(&query)));
    }
    let scope = Span::raw(match &browser.project_scope {
        ProjectScope::Project(id) => id.to_string(),
        ProjectScope::Projects(scope) => format!("default scope {scope}"),
        ProjectScope::All | ProjectScope::Directory(_) => "all projects".into(),
    })
    .bold();
    let mut filters = vec![
        scope.clone(),
        Span::raw(GAP),
        browser.status.label().fg(COLOR_MUTED),
    ];
    if browser.kind != KindFilter::All {
        filters.extend([Span::raw(GAP), browser.kind.label().fg(COLOR_MUTED)]);
    }
    let room = usize::from(filters_area.width);
    let input_width = if browser.searching {
        SEARCH_INPUT_WIDTH_MIN
    } else {
        0
    };
    // Typing keeps room for the query by dropping filters, then the scope.
    let line = [filters, vec![scope], Vec::new()]
        .into_iter()
        .map(|mut spans| {
            if !spans.is_empty() && !search.is_empty() {
                spans.push(Span::raw(GAP));
            }
            spans.extend(search.iter().cloned());
            Line::from(spans)
        })
        .reduce(|wide, narrow| {
            if wide.width() + input_width <= room {
                wide
            } else {
                narrow
            }
        })
        .unwrap_or_default();
    let used = u16::try_from(line.width())
        .unwrap_or(u16::MAX)
        .min(filters_area.width);
    frame.render_widget(Paragraph::new(line), filters_area);
    if app.browser.searching {
        let input = Rect::new(filters_area.x + used, area.y, filters_area.width - used, 1);
        let query = &mut app.browser.query;
        query.set_cursor_line_style(Style::default());
        query.set_cursor_style(Style::new().fg(COLOR_ACCENT_TEXT).bg(COLOR_ACCENT));
        query.set_placeholder_style(Style::new().fg(COLOR_MUTED));
        query.set_placeholder_text(match app.browser.search_mode {
            SearchMode::Ids => "IDs (ctrl-g: contents)",
            SearchMode::Contents => "contents (ctrl-g: IDs)",
        });
        frame.render_widget(&app.browser.query, input);
    }
}

/// `‹ list`, which returns to the list when tapped, then the shown record's identifier.
fn render_details_header(frame: &mut Frame, area: Rect, app: &mut App) {
    let back = Line::from(vec!["‹".fg(COLOR_ACCENT).bold(), Span::raw(" list")]);
    let back_width = u16::try_from(back.width()).unwrap_or(u16::MAX);
    let mut line = back;
    if let Some(record) = app.browser.current() {
        line.extend([Span::raw(GAP), Span::raw(record.id.as_str().to_string())]);
    }
    frame.render_widget(Paragraph::new(line), area);
    app.mouse_targets.push((
        Rect::new(area.x, area.y, back_width, 1).intersection(area),
        MouseAction::ShowList,
    ));
}

fn header_status(app: &App, width: u16) -> Line<'static> {
    if let Some(pending) = &app.pending {
        return Line::from(vec![
            ["◐", "◓", "◑", "◒"][app.tick % 4].fg(COLOR_ACCENT),
            Span::raw(" "),
            (if pending.writes {
                "saving…"
            } else {
                "loading…"
            })
            .fg(COLOR_MUTED),
        ]);
    }
    if let Some(edit) = &app.inline_edit {
        return Line::from(vec![
            "editing ".fg(COLOR_ACCENT),
            edit.id.as_str().to_string().fg(COLOR_ACCENT).bold(),
        ]);
    }
    let (feed, feed_short) = match &app.feed {
        FeedState::Connecting => (
            "connecting to changes".fg(COLOR_MUTED),
            "connecting".fg(COLOR_MUTED),
        ),
        FeedState::Live => ("live".fg(COLOR_MUTED), "live".fg(COLOR_MUTED)),
        FeedState::Stale { reason } => (
            format!("STALE: change feed lost ({}); reconnecting", clean(reason))
                .fg(COLOR_ALERT)
                .bold(),
            "STALE  r retries".fg(COLOR_ALERT).bold(),
        ),
    };
    let browser = &app.browser;
    let candidates = if app.compact_pane_shown() == Some(CompactPane::Details) {
        let shown = browser.current_row().map_or(0, |_| browser.selected + 1);
        let position = format!("{shown} of {}", browser.visible.len()).fg(COLOR_MUTED);
        vec![
            vec![position.clone(), feed],
            vec![position, feed_short.clone()],
            vec![feed_short],
        ]
    } else {
        let (visible, loaded) = (browser.records_matched, browser.records.len());
        let counts = if visible == loaded {
            format!(
                "{loaded} {}",
                if loaded == 1 { "record" } else { "records" }
            )
        } else {
            format!("{visible} of {loaded}")
        };
        let hidden = (browser.tasks_hidden > 0).then(|| format!("+{}", browser.tasks_hidden));
        let mut details = Vec::new();
        if let Some(hidden) = &hidden {
            details.push(format!("{hidden} hidden").fg(COLOR_MUTED));
        }
        if !browser.references.is_empty() {
            details.push(format!("{} marked", browser.references.len()).fg(COLOR_EMPHASIS));
        }
        let detailed = |feed: Span<'static>| {
            let mut spans = vec![counts.clone().fg(COLOR_MUTED)];
            spans.extend(details.iter().cloned());
            spans.push(feed);
            spans
        };
        vec![
            detailed(feed),
            detailed(feed_short.clone()),
            [format!("{visible}/{loaded}")]
                .into_iter()
                .chain(hidden)
                .map(|count| count.fg(COLOR_MUTED))
                .chain([feed_short.clone()])
                .collect(),
            vec![feed_short],
        ]
    };
    let budget = usize::from(width) * 3 / 5;
    candidates
        .into_iter()
        .map(|spans| {
            Line::from(
                spans
                    .into_iter()
                    .enumerate()
                    .flat_map(|(index, span)| {
                        (index > 0)
                            .then(|| Span::raw(GAP))
                            .into_iter()
                            .chain([span])
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .reduce(|wide, narrow| if wide.width() <= budget { wide } else { narrow })
        .unwrap_or_default()
}

/// A footer hint: the keys that run something, and what they do.
struct KeyHint {
    keys: HintKeys,
    label: &'static str,
}

enum HintKeys {
    /// One key, which a tap on the hint sends.
    Chord(Chord),
    /// Keys a tap cannot stand for, such as typing or a pair of arrows.
    Text(String),
}

impl KeyHint {
    fn chord(chord: Chord, label: &'static str) -> Self {
        Self {
            keys: HintKeys::Chord(chord),
            label,
        }
    }

    fn key(code: KeyCode, label: &'static str) -> Self {
        Self::chord(Chord::from(KeyEvent::new(code, KeyModifiers::NONE)), label)
    }

    fn control(character: char, label: &'static str) -> Self {
        Self::chord(
            Chord::from(KeyEvent::new(
                KeyCode::Char(character),
                KeyModifiers::CONTROL,
            )),
            label,
        )
    }

    fn text(keys: impl Into<String>, label: &'static str) -> Self {
        Self {
            keys: HintKeys::Text(keys.into()),
            label,
        }
    }

    fn keys_text(&self, arrangement: PaneArrangement) -> String {
        match (&self.keys, arrangement) {
            (HintKeys::Chord(chord), PaneArrangement::Compact) => chord.label_compact(),
            (HintKeys::Chord(chord), PaneArrangement::Stacked | PaneArrangement::SideBySide) => {
                chord.label()
            }
            (HintKeys::Text(text), _) => text.clone(),
        }
    }

    fn tap_key(&self) -> Option<KeyEvent> {
        match &self.keys {
            HintKeys::Chord(chord) => Some(KeyEvent::from(*chord)),
            HintKeys::Text(_) => None,
        }
    }
}

/// The message on the left and key hints on the right, or on the left in a compact footer
/// without a message. Messages take the room optional keys would use; an error may also keep
/// half the row, leaving only the essential key's name. A tap on a hint sends its key.
fn render_footer(frame: &mut Frame, area: Rect, app: &mut App) {
    app.hint_targets.clear();
    app.notice_area = Rect::default();
    let hints = footer_keys(app)
        .into_iter()
        .map(|hint| (hint.keys_text(app.arrangement), hint.label, hint.tap_key()))
        .collect::<Vec<_>>();
    let Some((essential, optional)) = hints.split_last() else {
        return;
    };
    let measure_hint = |key: &str, label: &str| key.width() + 1 + label.width();
    let width = usize::from(area.width);
    let notice_style = if app.notice.is_error() {
        Style::new().fg(COLOR_ALERT)
    } else {
        Style::new()
    };
    let mut notice = Line::default();
    if app.notice.is_error() {
        notice.push_span("! ".fg(COLOR_ALERT));
    }
    notice.push_span(Span::styled(clean(&app.notice.text), notice_style));
    let essential_label = (!app.notice.is_error()
        || notice.width().min(width / 2) + GAP.len() + measure_hint(&essential.0, essential.1)
            <= width)
        .then_some(essential.1);
    let essential_width = essential_label.map_or(essential.0.width(), |_| {
        measure_hint(&essential.0, essential.1)
    });
    let notice_width = notice
        .width()
        .min(width.saturating_sub(essential_width + GAP.len()));
    let room = width.saturating_sub(notice_width + if notice_width > 0 { GAP.len() } else { 0 });
    let mut shown_width = essential_width;
    let mut shown = Vec::new();
    for (key, label, tap) in optional {
        let next = shown_width + GAP.len() + measure_hint(key, label);
        if essential_label.is_none() || next > room {
            break;
        }
        shown.push((key, Some(*label), *tap));
        shown_width = next;
    }
    shown.push((&essential.0, essential_label, essential.2));
    let clipped = notice.width() > notice_width;
    let notice_width = u16::try_from(notice_width).unwrap_or(u16::MAX);
    app.notice_area = Rect::new(area.x, area.y, notice_width, 1);
    frame.render_widget(
        Paragraph::new(notice),
        Rect::new(
            area.x,
            area.y,
            notice_width.saturating_sub(u16::from(clipped)),
            1,
        ),
    );
    if clipped && notice_width > 0 {
        frame.render_widget(
            Paragraph::new(Span::styled("…", notice_style)),
            Rect::new(area.x + notice_width - 1, area.y, 1, 1),
        );
    }
    let shown_width = u16::try_from(shown_width)
        .unwrap_or(u16::MAX)
        .min(area.width);
    let hints_area = if app.arrangement == PaneArrangement::Compact && app.notice.text.is_empty() {
        Rect::new(area.x, area.y, shown_width, 1)
    } else {
        Rect::new(area.right() - shown_width, area.y, shown_width, 1)
    };
    let mut spans = Vec::new();
    let mut x = hints_area.x;
    for (index, (key, label, tap)) in shown.into_iter().enumerate() {
        if index > 0 {
            spans.push(Span::raw(GAP));
            x = x.saturating_add(u16::try_from(GAP.len()).unwrap_or(u16::MAX));
        }
        let hint_width = label.map_or(key.width(), |label| measure_hint(key, label));
        let hint_width = u16::try_from(hint_width).unwrap_or(u16::MAX);
        if let Some(tap) = tap {
            app.hint_targets.push((
                Rect::new(x, area.y, hint_width, 1).intersection(hints_area),
                tap,
            ));
        }
        x = x.saturating_add(hint_width);
        spans.push(Span::raw(key.clone()).bold());
        if let Some(label) = label {
            spans.extend([Span::raw(" "), label.fg(COLOR_MUTED)]);
        }
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), hints_area);
}

/// Key hints for the focused surface, most useful first; the last one is always shown.
fn footer_keys(app: &App) -> Vec<KeyHint> {
    let keymap = &app.keymap;
    let up_down = navigation_hint(keymap, Navigation::Up, Navigation::Down);
    let with_navigation = |label: &'static str, rest: Vec<KeyHint>| {
        up_down
            .clone()
            .map(|keys| KeyHint::text(keys, label))
            .into_iter()
            .chain(rest)
            .collect::<Vec<_>>()
    };
    let esc = |label| KeyHint::key(KeyCode::Esc, label);
    let enter = |label| KeyHint::key(KeyCode::Enter, label);
    if app.notice.details.is_some() {
        return with_navigation("scroll", vec![esc("close")]);
    }
    if app.inline_edit.is_some() {
        return vec![
            KeyHint::text(":q!", "discard"),
            KeyHint::control('q', "normal: save/return"),
        ];
    }
    if app.confirmation.is_some() {
        return navigation_hint(keymap, Navigation::Left, Navigation::Right)
            .map(|keys| KeyHint::text(keys, "choose"))
            .into_iter()
            .chain([esc("cancel"), enter("answer")])
            .collect();
    }
    match &app.dialog {
        Some(Dialog::Blockers(_)) => {
            return vec![
                KeyHint::text("type", "search"),
                KeyHint::text("↑↓", "move"),
                KeyHint::key(KeyCode::Char(' '), "mark"),
                esc("return"),
                enter("apply"),
            ];
        }
        Some(Dialog::Groups(_)) => {
            return vec![
                KeyHint::text("type", "filter or name a new path"),
                KeyHint::text("↑↓", "move"),
                esc("return"),
                enter("apply"),
            ];
        }
        Some(Dialog::Grouping(review)) => {
            return match (&app.pending, &review.items) {
                (Some(pending), _) if !pending.writes => vec![esc("cancel")],
                (None, Some(_)) => with_navigation(
                    "move",
                    vec![
                        KeyHint::key(KeyCode::Char(' '), "accept/reject"),
                        esc("discard"),
                        KeyHint::control('s', "apply"),
                    ],
                ),
                _ => vec![esc("close")],
            };
        }
        Some(Dialog::Inspection { .. }) => {
            return with_navigation("scroll", vec![esc("return"), enter("accept saved state")]);
        }
        Some(Dialog::Help { .. }) => return with_navigation("scroll", vec![esc("return")]),
        Some(Dialog::Projects { .. } | Dialog::Actions { .. }) => {
            return with_navigation("move", vec![esc("return"), enter("select")]);
        }
        None => {}
    }
    if let Some(draft) = &app.draft {
        let inspect = |label| KeyHint::key(KeyCode::F(5), label);
        return if draft.requires_inspection {
            vec![esc("return"), inspect("inspect saved state")]
        } else if matches!(draft.kind, DraftKind::Tier { .. }) {
            with_navigation(
                "choose",
                vec![enter("save"), esc("return"), KeyHint::text("0–4", "save")],
            )
        } else {
            vec![
                KeyHint::key(KeyCode::Tab, "field"),
                inspect("inspect"),
                esc("return"),
                KeyHint::control('s', "save"),
            ]
        };
    }
    if app.browser.searching {
        return search_keys(app.arrangement);
    }
    browse_keys(app)
}

fn search_keys(arrangement: PaneArrangement) -> Vec<KeyHint> {
    let esc = KeyHint::key(KeyCode::Esc, "leave");
    let toggle = KeyHint::control('g', "IDs/contents");
    let move_selection = KeyHint::text("↑↓", "move");
    match arrangement {
        PaneArrangement::Compact => vec![
            KeyHint::key(KeyCode::Enter, "done"),
            esc,
            move_selection,
            toggle,
        ],
        PaneArrangement::Stacked | PaneArrangement::SideBySide => vec![
            move_selection,
            toggle,
            esc,
            KeyHint::key(KeyCode::Enter, "keep query"),
        ],
    }
}

fn browse_keys(app: &App) -> Vec<KeyHint> {
    let mut keys = Vec::new();
    if app.pending.as_ref().is_some_and(|pending| !pending.writes) {
        keys.push(KeyHint::key(KeyCode::Esc, "cancel read"));
    }
    let actions = |actions: &[(KeyAction, &'static str)]| {
        actions
            .iter()
            .filter_map(|(action, label)| {
                app.keymap
                    .chord(*action)
                    .map(|chord| KeyHint::chord(chord, label))
            })
            .collect::<Vec<_>>()
    };
    if let Some(pane) = app.compact_pane_shown() {
        keys.extend(actions(&[
            (KeyAction::Edit, "edit"),
            match pane {
                CompactPane::List => (KeyAction::Search, "search"),
                CompactPane::Details => (KeyAction::Navigate(Navigation::Left), "list"),
            },
            (KeyAction::Actions, "actions"),
            (KeyAction::Help, "keys"),
        ]));
        return keys;
    }
    keys.extend(actions(&[
        (KeyAction::Edit, "edit"),
        (KeyAction::Search, "search"),
        (KeyAction::Actions, "actions"),
    ]));
    if app.browser.tree.has_folds() {
        keys.extend(
            navigation_hint(&app.keymap, Navigation::Left, Navigation::Right)
                .map(|keys| KeyHint::text(keys, "fold")),
        );
    }
    keys.extend(actions(&[
        (
            KeyAction::ToggleList,
            if app.records_hidden {
                "show list"
            } else {
                "hide list"
            },
        ),
        (KeyAction::Priority, "priority"),
        (KeyAction::Effort, "effort"),
        (KeyAction::Status, "status"),
        (KeyAction::Project, "project"),
        (KeyAction::Quit, "quit"),
        (KeyAction::Help, "keys"),
    ]));
    keys
}

/// The first keys of a navigation pair; arrows read as one glyph pair, such as `↑↓`.
fn navigation_hint(keymap: &Keymap, first: Navigation, second: Navigation) -> Option<String> {
    let first = keymap.hint(KeyAction::Navigate(first))?;
    let second = keymap.hint(KeyAction::Navigate(second))?;
    let arrows = |key: &str| key.chars().all(|character| "↑↓←→".contains(character));
    Some(if arrows(&first) && arrows(&second) {
        format!("{first}{second}")
    } else {
        format!("{first}/{second}")
    })
}

fn render_notice_details(frame: &mut Frame, bounds: Rect, app: &mut App) {
    let area = popup(bounds, app.arrangement.popup_width_percent(94), 90);
    let block = panel(if app.notice.is_error() {
        " Error "
    } else {
        " Message "
    });
    let inner = block.inner(area);
    let paragraph = Paragraph::new(
        app.notice
            .text
            .lines()
            .map(|line| Line::from(clean(line)))
            .collect::<Vec<_>>(),
    )
    .style(if app.notice.is_error() {
        Style::new().fg(COLOR_ALERT)
    } else {
        Style::new()
    })
    .wrap(Wrap { trim: false });
    let Some(details) = &mut app.notice.details else {
        return;
    };
    details.scroll_max = u16::try_from(
        paragraph
            .line_count(inner.width)
            .saturating_sub(usize::from(inner.height)),
    )
    .unwrap_or(u16::MAX);
    details.scroll = details.scroll.min(details.scroll_max);
    frame.render_widget(Clear, area);
    frame.render_widget(paragraph.scroll((details.scroll, 0)).block(block), area);
}

/// Returns the selected row so the divider can point at it.
fn render_records(frame: &mut Frame, area: Rect, app: &mut App) -> Option<Rect> {
    if app.arrangement == PaneArrangement::Compact {
        render_compact_records(frame, area, app);
        return None;
    }
    app.mouse_targets.push((area, MouseAction::ScrollRecords));
    let start = app
        .browser
        .selected
        .saturating_sub(usize::from(area.height) / 2);
    let positions = start
        ..app
            .browser
            .visible
            .len()
            .min(start + usize::from(area.height));
    let matched_lines = positions
        .clone()
        .map(
            |position| match app.browser.tree.row(app.browser.visible[position]).kind {
                ListRowKind::Record(record) => app.browser.content_match_line(record),
                ListRowKind::Group { .. } => None,
            },
        )
        .collect::<Vec<_>>();
    let browser = &app.browser;
    let containers = container_colors(browser, positions.end);
    let rows = positions
        .clone()
        .zip(matched_lines)
        .map(|(position, matched_line)| {
            let row = browser.visible[position];
            let fold = row_fold(browser, position);
            let record = browser.row_record(row);
            let marked = record
                .id
                .task()
                .is_some_and(|id| browser.references.contains(id));
            record_row(
                record,
                &ListRowView {
                    row: browser.tree.row(row),
                    fold,
                    marked,
                    containers: &containers[position],
                },
                matched_line,
            )
        })
        .collect::<Vec<_>>();
    if rows.is_empty() {
        render_no_records(frame, area);
        return None;
    }
    let heights = rows.iter().map(ListItem::height).collect::<Vec<_>>();
    let selected = app.browser.selected - start;
    let mut state = ListState::default().with_selected(Some(selected));
    frame.render_stateful_widget(
        List::new(rows).highlight_style(focus_style()),
        area,
        &mut state,
    );
    let mut y = area.y;
    let mut selected_row = None;
    for (position, (listed, height)) in positions.zip(heights).enumerate().skip(state.offset()) {
        let height = u16::try_from(height).unwrap_or(u16::MAX);
        if height > area.bottom() - y || area.width == 0 {
            break;
        }
        let row = Rect::new(area.x, y, area.width, height);
        if position == selected {
            selected_row = Some(row);
        }
        app.mouse_targets.push((
            row,
            MouseAction::Row {
                row: app.browser.visible[listed],
                tap: RowTap::Select,
            },
        ));
        y += height;
    }
    selected_row
}

fn render_no_records(frame: &mut Frame, area: Rect) {
    frame.render_widget(
        Paragraph::new(vec![
            Line::from("No matching records."),
            Line::from("Change the search, status, or project filter.").fg(COLOR_MUTED),
        ])
        .wrap(Wrap { trim: true }),
        inset(area),
    );
}

/// Lays out items of varying height around the selection, which stays whole and near the
/// middle; a tap on an item opens its details, or toggles its fold on a chevron or group line.
fn render_compact_records(frame: &mut Frame, area: Rect, app: &mut App) {
    app.mouse_targets.push((area, MouseAction::ScrollRecords));
    let visible_count = app.browser.visible.len();
    if visible_count == 0 {
        render_no_records(frame, area);
        return;
    }
    let height = usize::from(area.height);
    if height == 0 || area.width == 0 {
        return;
    }
    let selected = app.browser.selected.min(visible_count - 1);
    // Every item takes at least one line, so at most `height` items show on either side.
    let first = selected.saturating_sub(height);
    let end = visible_count.min(selected + height + 1);
    let items = compact_items(&mut app.browser, first..end, usize::from(area.width));
    let heights = items
        .iter()
        .map(|item| item.lines.len())
        .collect::<Vec<_>>();
    let shown = compact_window(&heights, selected - first, height);
    let mut y = area.y;
    for index in shown {
        let item = &items[index];
        let lines_shown = item.lines.len().min(usize::from(area.bottom() - y));
        let Ok(lines_shown_u16) = u16::try_from(lines_shown) else {
            break;
        };
        if lines_shown == 0 {
            break;
        }
        for (line, line_y) in item.lines.iter().take(lines_shown).zip(y..) {
            frame
                .buffer_mut()
                .set_line(area.x, line_y, line, area.width);
        }
        let item_area = Rect::new(area.x, y, area.width, lines_shown_u16);
        if first + index == selected {
            frame.buffer_mut().set_style(item_area, focus_style());
        }
        let row = app.browser.visible[first + index];
        app.mouse_targets.extend(
            item.tap_areas(item_area)
                .into_iter()
                .filter(|(area, _)| !area.is_empty())
                .map(|(area, tap)| (area, MouseAction::Row { row, tap })),
        );
        y += lines_shown_u16;
    }
}

/// The compact items at `positions` of the visible rows.
fn compact_items(
    browser: &mut Browser,
    positions: std::ops::Range<usize>,
    width: usize,
) -> Vec<CompactItem> {
    let matched_lines = positions
        .clone()
        .map(
            |position| match browser.tree.row(browser.visible[position]).kind {
                ListRowKind::Record(record) => browser.content_match_line(record),
                ListRowKind::Group { .. } => None,
            },
        )
        .collect::<Vec<_>>();
    let browser = &*browser;
    let containers = container_colors(browser, positions.end);
    positions
        .zip(matched_lines)
        .map(|(position, matched_line)| {
            let row = browser.visible[position];
            let record = browser.row_record(row);
            compact_item(
                record,
                &ListRowView {
                    row: browser.tree.row(row),
                    fold: row_fold(browser, position),
                    marked: record
                        .id
                        .task()
                        .is_some_and(|id| browser.references.contains(id)),
                    containers: &containers[position],
                },
                matched_line,
                width,
            )
        })
        .collect()
}

/// The indexes of the items to draw in `height` lines: the selected one whole and centered when
/// the items around it allow, then as many below and above as fill the lines.
fn compact_window(heights: &[usize], selected: usize, height: usize) -> std::ops::Range<usize> {
    let selected_height = heights[selected].min(height);
    let above_max = (height - selected_height) / 2;
    let (mut start, mut used) = (selected, 0);
    while start > 0 && used + heights[start - 1] <= above_max {
        start -= 1;
        used += heights[start];
    }
    used += selected_height;
    let mut stop = selected + 1;
    while stop < heights.len() && used < height {
        used += heights[stop];
        stop += 1;
    }
    while start > 0 && used + heights[start - 1] <= height {
        start -= 1;
        used += heights[start];
    }
    start..stop
}

fn row_fold(browser: &Browser, position: usize) -> RowFold {
    if !browser.tree.has_members(browser.visible[position]) {
        RowFold::Leaf
    } else if browser.row_open(position) {
        RowFold::Open
    } else {
        RowFold::Closed
    }
}

/// One compact list item: its lines, and the part whose tap toggles its fold.
struct CompactItem {
    lines: Vec<Line<'static>>,
    fold_tap: FoldTap,
}

impl CompactItem {
    /// The parts of the item drawn at `area` and what a tap on each does.
    fn tap_areas(&self, area: Rect) -> Vec<(Rect, RowTap)> {
        let rest = Rect::new(
            area.x,
            area.y + 1,
            area.width,
            area.height.saturating_sub(1),
        );
        match self.fold_tap {
            FoldTap::None => vec![(area, RowTap::OpenDetails)],
            FoldTap::FirstLine => vec![
                (Rect::new(area.x, area.y, area.width, 1), RowTap::ToggleFold),
                (rest, RowTap::OpenDetails),
            ],
            FoldTap::Chevron(width) => {
                let width = width.min(area.width);
                vec![
                    (Rect::new(area.x, area.y, width, 1), RowTap::ToggleFold),
                    (
                        Rect::new(area.x + width, area.y, area.width - width, 1),
                        RowTap::OpenDetails,
                    ),
                    (rest, RowTap::OpenDetails),
                ]
            }
        }
    }
}

#[derive(Clone, Copy)]
enum FoldTap {
    None,
    /// A group's own line.
    FirstLine,
    /// The first line's columns through a blocker's chevron.
    Chevron(u16),
}

/// A group is its `⏵ name count` line and, while folded, its representative below; a task's
/// title wraps beside its identifier, aligned under the title's first column.
fn compact_item(
    record: &Record,
    view: &ListRowView,
    matched_line: Option<usize>,
    width: usize,
) -> CompactItem {
    let gutter = if view.marked {
        "+".fg(COLOR_EMPHASIS)
    } else if record.running.is_some() {
        "●".fg(record_color(record))
    } else {
        Span::raw(" ")
    };
    let stripes = view
        .containers
        .iter()
        .map(|container| match container {
            Some(color) => "▎ ".fg(*color),
            None => Span::raw("  "),
        })
        .collect::<Vec<_>>();
    let line_start = |gutter: Span<'static>, fold: Span<'static>| {
        let mut spans = vec![gutter];
        spans.extend(stripes.iter().cloned());
        spans.push(fold);
        spans
    };
    let prefix_width = 1 + 2 * view.containers.len() + 2;
    let tint = match &view.row.kind {
        ListRowKind::Group { path, .. } => group_color(path),
        ListRowKind::Record(_) => COLOR_ACCENT,
    };
    let chevron = match view.fold {
        RowFold::Leaf => Span::raw("  "),
        RowFold::Closed => "⏵ ".fg(tint),
        RowFold::Open => "⏷ ".fg(tint),
    };
    let task_lines = |first: Vec<Span<'static>>, suffix: Option<String>| {
        compact_task_lines(
            record,
            &first,
            &line_start(Span::raw(" "), Span::raw("  ")),
            width.saturating_sub(prefix_width),
            suffix,
        )
    };
    let (mut lines, fold_tap) = match &view.row.kind {
        ListRowKind::Group { path, .. } => {
            let label = if view.row.depth == 0 {
                path.as_str()
            } else {
                path.rsplit('/').next().unwrap_or(path.as_str())
            };
            let mut heading = line_start(Span::raw(" "), chevron);
            heading.extend([
                Span::raw(clean(label)).fg(tint).bold(),
                format!(" {}", view.row.folded_count).fg(COLOR_MUTED),
            ]);
            let mut lines = vec![Line::from(heading)];
            if view.fold != RowFold::Open {
                lines.extend(task_lines(line_start(gutter, Span::raw("  ")), None));
            }
            (lines, FoldTap::FirstLine)
        }
        ListRowKind::Record(_) => {
            let fold_tap = if view.fold == RowFold::Leaf {
                FoldTap::None
            } else {
                FoldTap::Chevron(u16::try_from(prefix_width).unwrap_or(u16::MAX))
            };
            let suffix =
                (view.fold == RowFold::Closed).then(|| format!("+{}", view.row.folded_count));
            (task_lines(line_start(gutter, chevron), suffix), fold_tap)
        }
    };
    if let Some((number, text)) =
        matched_line.and_then(|number| record.body().lines().nth(number).map(|text| (number, text)))
    {
        let mut spans = line_start(Span::raw(" "), Span::raw("  "));
        let label = format!(
            "{:<width$}",
            format!(":{}", number + 1),
            width = COMPACT_ID_WIDTH
        );
        let room = width.saturating_sub(prefix_width + label.width());
        spans.extend([
            label.fg(COLOR_MUTED),
            truncate_to_width(&clean_truncated(text.trim(), 240), room).fg(COLOR_MUTED),
        ]);
        lines.push(Line::from(spans));
    }
    CompactItem { lines, fold_tap }
}

/// The identifier, then the title wrapped in at most `COMPACT_TITLE_ROWS_MAX` rows of
/// `width` columns that each continuation row starts with `continuation` below; `suffix`,
/// such as a blocker's `+2`, ends the last row.
fn compact_task_lines(
    record: &Record,
    first: &[Span<'static>],
    continuation: &[Span<'static>],
    width: usize,
    suffix: Option<String>,
) -> Vec<Line<'static>> {
    let faint = |span: Span<'static>| {
        if record.blocked {
            span.dim().italic()
        } else {
            span
        }
    };
    let id = format!(
        "{:<width$} ",
        record.id.as_str(),
        width = COMPACT_ID_WIDTH - 1
    );
    let id_width = id.width();
    let suffix = suffix.map(|suffix| format!(" {suffix}"));
    let rows = compact_title_rows(
        &clean(&record.title),
        width.saturating_sub(id_width).max(1),
        suffix
            .as_deref()
            .map_or(0, unicode_width::UnicodeWidthStr::width),
    );
    let last = rows.len() - 1;
    rows.into_iter()
        .enumerate()
        .map(|(number, row)| {
            let mut spans = if number == 0 {
                let mut spans = first.to_vec();
                spans.push(faint(id.clone().fg(record_color(record))));
                spans
            } else {
                let mut spans = continuation.to_vec();
                spans.push(Span::raw(" ".repeat(id_width)));
                spans
            };
            spans.push(faint(Span::raw(row)));
            if number == last
                && let Some(suffix) = &suffix
            {
                spans.push(suffix.clone().fg(COLOR_MUTED));
            }
            Line::from(spans)
        })
        .collect()
}

/// Word-wraps `title` into at most `COMPACT_TITLE_ROWS_MAX` rows of `width`, ending in `…` when
/// cut, with room for `suffix_width` columns after the last row.
fn compact_title_rows(title: &str, width: usize, suffix_width: usize) -> Vec<String> {
    let mut rows = markdown::wrap_rows(title.to_string(), width, width)
        .take(COMPACT_TITLE_ROWS_MAX + 1)
        .collect::<Vec<_>>();
    let cut = rows.len() > COMPACT_TITLE_ROWS_MAX;
    rows.truncate(COMPACT_TITLE_ROWS_MAX);
    let room = width.saturating_sub(suffix_width);
    let full = rows.len() == COMPACT_TITLE_ROWS_MAX;
    match rows.last_mut() {
        None => rows.push(String::new()),
        Some(last) if cut => *last = truncate_to_width(&format!("{last} …"), room),
        Some(last) if last.width() > room && full => *last = truncate_to_width(last, room),
        Some(last) if last.width() > room => rows.push(String::new()),
        Some(_) => {}
    }
    rows
}

/// Whether a list row folds members and shows them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RowFold {
    Leaf,
    Closed,
    Open,
}

struct ListRowView<'a> {
    row: &'a ListRow,
    fold: RowFold,
    marked: bool,
    /// The color of each enclosing group, outermost first; `None` for an enclosing blocker.
    containers: &'a [Option<Color>],
}

/// The enclosing group colors of every visible row before `end`, read in one pass so that a
/// group's members share its stripe.
fn container_colors(browser: &Browser, end: usize) -> Vec<Vec<Option<Color>>> {
    let mut enclosing: Vec<Option<Color>> = Vec::new();
    let mut colors = Vec::with_capacity(end);
    for row in &browser.visible[..end] {
        let row = browser.tree.row(*row);
        enclosing.resize(row.depth, None);
        colors.push(enclosing.clone());
        enclosing.push(match &row.kind {
            ListRowKind::Group { path, .. } => Some(group_color(path)),
            ListRowKind::Record(_) => None,
        });
    }
    colors
}

fn group_color(path: &str) -> Color {
    let color = task_group_color(path);
    Color::Rgb(color.red(), color.green(), color.blue())
}

/// A one-column gutter marks references (`+`) and running tasks (`●`). Members of a group carry
/// its colored stripe and members of a blocker indent two columns. Folded rows start with `⏵`,
/// expanded ones with `⏷`, in the group's color for groups; a collapsed group shows its
/// representative, and blocked tasks render faint and italic.
fn record_row(
    record: &Record,
    view: &ListRowView,
    matched_line: Option<usize>,
) -> ListItem<'static> {
    let color = record_color(record);
    let gutter = if view.marked {
        "+".fg(COLOR_EMPHASIS)
    } else if record.running.is_some() {
        "●".fg(color)
    } else {
        Span::raw(" ")
    };
    let faint = |span: Span<'static>| {
        if record.blocked {
            span.dim().italic()
        } else {
            span
        }
    };
    let mut spans = vec![gutter];
    spans.extend(view.containers.iter().map(|container| match container {
        Some(color) => "▎ ".fg(*color),
        None => Span::raw("  "),
    }));
    let tint = match &view.row.kind {
        ListRowKind::Group { path, .. } => group_color(path),
        ListRowKind::Record(_) => COLOR_ACCENT,
    };
    spans.push(match view.fold {
        // Leaves fill the marker's column so identifiers align across rows.
        RowFold::Leaf => Span::raw("  "),
        RowFold::Closed => "⏵ ".fg(tint),
        RowFold::Open => "⏷ ".fg(tint),
    });
    match &view.row.kind {
        ListRowKind::Group { path, .. } => {
            let label = if view.row.depth == 0 {
                path.as_str()
            } else {
                path.rsplit('/').next().unwrap_or(path.as_str())
            };
            spans.extend([
                Span::raw(clean(label)).fg(tint).bold(),
                format!(" {}", view.row.folded_count).fg(COLOR_MUTED),
            ]);
            if view.fold != RowFold::Open {
                spans.extend([
                    Span::raw(GAP),
                    faint(record.id.as_str().to_string().fg(color)),
                    Span::raw(" "),
                    faint(Span::raw(clean(&record.title))),
                ]);
            }
        }
        ListRowKind::Record(_) => {
            spans.extend([
                faint(format!("{:<9} ", record.id.as_str()).fg(color)),
                faint(Span::raw(clean(&record.title))),
            ]);
            if view.fold == RowFold::Closed {
                spans.push(format!(" +{}", view.row.folded_count).fg(COLOR_MUTED));
            }
        }
    }
    let line = Line::from(spans);
    let Some((number, text)) = matched_line
        .and_then(|number| record.body().lines().nth(number).map(|text| (number, text)))
    else {
        return ListItem::new(line);
    };
    let indent = "  ".repeat(view.containers.len() + 1);
    ListItem::new(vec![
        line,
        Line::from(format!(
            " {indent}{:<9} {}",
            format!(":{}", number + 1),
            clean_truncated(text.trim(), 240)
        ))
        .fg(COLOR_MUTED),
    ])
}

/// Points the selected row at the preview it opens; turns the divider accent while editing.
fn render_divider(
    buffer: &mut Buffer,
    divider: &Divider,
    selected_row: Option<Rect>,
    editing: bool,
) {
    let style = Style::new().fg(if editing { COLOR_ACCENT } else { COLOR_RULE });
    match divider {
        Divider::Hidden => {}
        Divider::Vertical(area) => {
            for y in area.top()..area.bottom() {
                if selected_row.is_some_and(|row| row.y == y) {
                    buffer[(area.x, y)]
                        .set_symbol("▶")
                        .set_style(Style::new().fg(COLOR_ACCENT));
                } else {
                    buffer[(area.x, y)].set_symbol("│").set_style(style);
                }
            }
        }
        Divider::Horizontal(area) => {
            for x in area.left()..area.right() {
                buffer[(x, area.y)].set_symbol("─").set_style(style);
            }
        }
    }
}

fn render_content(frame: &mut Frame, area: Rect, app: &mut App) {
    if app.inline_edit.is_some() {
        render_inline_edit(frame, app);
    } else {
        render_preview(frame, area, app);
    }
}

fn render_inline_edit(frame: &mut Frame, app: &App) {
    let Some(edit) = &app.inline_edit else {
        return;
    };
    let area = app.editor_area;
    let screen = edit.screen.lock().unwrap_or_else(PoisonError::into_inner);
    for (row, line) in (0..screen.size().1).zip(area.rows()) {
        render_nvim_row(frame.buffer_mut(), &screen, row, line);
    }
    if app.notice.details.is_none()
        && let Some((row, column)) = screen.cursor()
        && let (Ok(row), Ok(column)) = (u16::try_from(row), u16::try_from(column))
        && row < area.height
        && column < area.width
    {
        frame.set_cursor_position(Position::new(area.x + column, area.y + row));
    }
}

fn render_nvim_row(buffer: &mut Buffer, screen: &NvimScreen, row: usize, area: Rect) {
    for (column, x) in (0..screen.size().0).zip(area.x..area.right()) {
        let Some((symbol, style)) = screen.cell(row, column) else {
            return;
        };
        // A clipped wide character would draw over the next pane.
        let clipped = x + 1 == area.right()
            && screen
                .cell(row, column + 1)
                .is_some_and(|(next, _)| next.is_empty());
        let symbol = if clipped { " " } else { symbol };
        if !symbol.is_empty() {
            buffer[(x, area.y)].set_symbol(symbol).set_style(style);
        }
    }
}

/// A heading that stays in place (title, facts, diagnostic, path) above the scrolling body.
fn render_preview(frame: &mut Frame, area: Rect, app: &mut App) {
    app.mouse_targets.push((area, MouseAction::ScrollPreview));
    let area = match app.arrangement {
        PaneArrangement::Compact => area,
        PaneArrangement::Stacked | PaneArrangement::SideBySide => inset(area),
    };
    let Some(index) = app
        .browser
        .current_row()
        .map(|row| app.browser.tree.row(row).record())
    else {
        return;
    };
    let record = &app.browser.records[index];
    let heading = PreviewHeading::new(record, area.width, app.home_directory.as_deref());
    let heading_rows = heading
        .lines
        .len()
        .min((usize::from(area.height) / 2).max(1));
    for (line, row) in heading.lines.iter().take(heading_rows).zip(area.rows()) {
        frame.buffer_mut().set_line(row.x, row.y, line, row.width);
    }
    if let Some(id) = record.id.task() {
        for target in heading.tier_targets {
            if target.row < heading_rows
                && let Ok(row) = u16::try_from(target.row)
            {
                app.mouse_targets.push((
                    Rect::new(area.x + target.x, area.y + row, target.width, 1).intersection(area),
                    MouseAction::EditTier {
                        id: id.clone(),
                        field: target.field,
                    },
                ));
            }
        }
    }
    let body_top = area
        .y
        .saturating_add(u16::try_from(heading_rows + 1).unwrap_or(u16::MAX));
    if body_top >= area.bottom() {
        return;
    }
    let body_area = Rect::new(area.x, body_top, area.width, area.bottom() - body_top);
    let key = PreviewBodyKey {
        records_generation: app.browser.records_generation,
        record_index: index,
        width: area.width,
        body_address: record.body().as_ptr().addr(),
        body_length: record.body().len(),
    };
    if app.preview_body.as_ref().is_none_or(|body| body.key != key) {
        app.preview_body = Some(PreviewBody {
            layout: BodyLayout::new(area.width),
            key,
        });
    }
    let Some(PreviewBody { layout, .. }) = &mut app.preview_body else {
        return;
    };
    let source = record.body();
    let height = usize::from(body_area.height);
    if let Some(line) = app.browser.preview_anchor_line.take() {
        app.browser.preview_scroll = layout.row_of_source_line(source, line);
    }
    layout.extend_to_rows(source, app.browser.preview_scroll.saturating_add(height));
    // Until the body ends, the next frame lays out as far as the preview scrolls.
    app.browser.preview_scroll_max = if layout.is_complete() {
        layout.lines().len().saturating_sub(height)
    } else {
        usize::MAX
    };
    app.browser.preview_scroll = app
        .browser
        .preview_scroll
        .min(app.browser.preview_scroll_max);
    for (line, row) in layout
        .lines()
        .iter()
        .skip(app.browser.preview_scroll)
        .zip(body_area.rows())
    {
        frame.buffer_mut().set_line(row.x, row.y, line, row.width);
    }
}

struct PreviewHeading {
    lines: Vec<Line<'static>>,
    tier_targets: Vec<TierTarget>,
}

/// A clickable priority or effort fact, relative to the heading.
struct TierTarget {
    row: usize,
    x: u16,
    width: u16,
    field: TierField,
}

impl PreviewHeading {
    fn new(record: &Record, width: u16, home_directory: Option<&Path>) -> Self {
        let width = usize::from(width).max(1);
        let mut lines = title_lines(record, width);
        let (facts, tier_targets) = fact_lines(record, width, lines.len());
        lines.extend(facts);
        if let Some(diagnostic) = &record.diagnostic {
            lines.extend(
                markdown::wrap(clean(diagnostic), width, width)
                    .into_iter()
                    .take(DIAGNOSTIC_ROWS_MAX)
                    .map(|row| Line::from(row).fg(COLOR_ALERT)),
            );
        }
        lines.push(Line::from(path_label(&record.path, home_directory, width)).fg(COLOR_MUTED));
        Self {
            lines,
            tier_targets,
        }
    }
}

/// The identifier, then the title wrapped below its start in at most two rows.
fn title_lines(record: &Record, width: usize) -> Vec<Line<'static>> {
    let id = record.id.as_str();
    let title_offset = id.width() + GAP.len();
    let hanging = if width.saturating_sub(title_offset) >= TITLE_HANGING_WIDTH_MIN {
        title_offset
    } else {
        0
    };
    let mut title = markdown::wrap(
        clean(&record.title),
        width.saturating_sub(title_offset).max(1),
        width - hanging,
    );
    if title.len() > TITLE_ROWS_MAX {
        title.truncate(TITLE_ROWS_MAX);
        if let Some(last) = title.last_mut() {
            *last = truncate_to_width(&format!("{last} …"), width - hanging);
        }
    }
    title
        .into_iter()
        .enumerate()
        .map(|(number, row)| {
            let mut spans = if number == 0 {
                vec![
                    id.to_string().fg(record_color(record)).bold(),
                    Span::raw(GAP),
                ]
            } else {
                vec![Span::raw(" ".repeat(hanging))]
            };
            spans.push(row.bold());
            Line::from(spans)
        })
        .collect()
}

/// Labeled facts flowing across rows that start at `first_row` of the heading; tasks lead with
/// their clickable priority and effort.
fn fact_lines(
    record: &Record,
    width: usize,
    first_row: usize,
) -> (Vec<Line<'static>>, Vec<TierTarget>) {
    let mut facts = Vec::new();
    if record.id.task().is_some() {
        for (label, tier, field) in [
            (
                "priority",
                record.priority.as_ref().map(AsRef::as_ref),
                TierField::Priority,
            ),
            (
                "effort",
                record.effort.as_ref().map(AsRef::as_ref),
                TierField::Effort,
            ),
        ] {
            facts.push((label, tier.unwrap_or("none").to_string(), Some(field)));
        }
    }
    facts.extend(
        record
            .metadata
            .iter()
            .map(|(label, value)| (label.as_str(), clean(value), None)),
    );
    let mut lines = Vec::new();
    let mut tier_targets = Vec::new();
    let mut spans = Vec::new();
    let mut used = 0;
    for (label, value, field) in facts {
        let label_width = label.width() + 1;
        let value = truncate_to_width(&value, width.saturating_sub(label_width).max(1));
        let fact_width = label_width + value.width();
        if used > 0 && used + FACT_GAP.len() + fact_width > width {
            lines.push(Line::from(std::mem::take(&mut spans)));
            used = 0;
        }
        if used > 0 {
            spans.push(Span::raw(FACT_GAP));
            used += FACT_GAP.len();
        }
        if let Some(field) = field {
            tier_targets.push(TierTarget {
                row: first_row + lines.len(),
                x: u16::try_from(used).unwrap_or(u16::MAX),
                width: u16::try_from(fact_width).unwrap_or(u16::MAX),
                field,
            });
        }
        spans.extend([format!("{label} ").fg(COLOR_MUTED), Span::raw(value)]);
        used += fact_width;
    }
    if !spans.is_empty() {
        lines.push(Line::from(spans));
    }
    (lines, tier_targets)
}

/// Shortens the home directory to `~` and keeps the file name when the path is too wide.
fn path_label(path: &Path, home_directory: Option<&Path>, width: usize) -> String {
    let label = clean(
        &match home_directory.and_then(|home| path.strip_prefix(home).ok()) {
            Some(relative) => format!("~/{}", relative.display()),
            None => path.display().to_string(),
        },
    );
    if label.width() <= width {
        return label;
    }
    let mut tail = Vec::new();
    let mut tail_width = 1;
    for character in label.chars().rev() {
        tail_width += character.width().unwrap_or(0);
        if tail_width > width {
            break;
        }
        tail.push(character);
    }
    std::iter::once('…').chain(tail.into_iter().rev()).collect()
}

fn truncate_to_width(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_string();
    }
    let mut truncated = String::new();
    let mut truncated_width = 1;
    for character in text.chars() {
        truncated_width += character.width().unwrap_or(0);
        if truncated_width > width {
            break;
        }
        truncated.push(character);
    }
    truncated.push('…');
    truncated
}

/// Leaves one column on each side so text never touches the divider or terminal edge.
fn inset(area: Rect) -> Rect {
    if area.width <= 2 {
        return area;
    }
    Rect::new(area.x + 1, area.y, area.width - 2, area.height)
}

fn focus_style() -> Style {
    Style::new().fg(COLOR_ACCENT_TEXT).bg(COLOR_ACCENT).bold()
}

fn render_draft(frame: &mut Frame, bounds: Rect, app: &mut App) {
    if app
        .draft
        .as_ref()
        .is_some_and(|draft| matches!(draft.kind, DraftKind::Tier { .. }))
    {
        render_tier_picker(frame, bounds, app);
        return;
    }
    let Some(draft) = &mut app.draft else {
        return;
    };
    let area = popup(bounds, app.arrangement.popup_width_percent(86), 86);
    frame.render_widget(Clear, area);
    let block = panel(format!(" {} ", draft.title()));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [fields_area, advice_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(4)]).areas(inner);
    let constraints = draft
        .fields
        .iter()
        .map(|field| {
            if field.kind == FieldKind::Body {
                Constraint::Min(4)
            } else {
                Constraint::Length(3)
            }
        })
        .collect::<Vec<_>>();
    let areas = Layout::vertical(constraints).split(fields_area);
    for (index, (field, area)) in draft.fields.iter_mut().zip(areas.iter()).enumerate() {
        let focused = index == draft.focused;
        field.input.set_block(
            panel(format!(" {} ", field.label)).border_style(Style::new().fg(if focused {
                COLOR_ACCENT
            } else {
                COLOR_MUTED
            })),
        );
        field
            .input
            .set_cursor_line_style(Style::new().bg(if focused {
                COLOR_FOCUSED_ROW
            } else {
                Color::Reset
            }));
        field.input.set_cursor_style(if focused {
            Style::new().fg(COLOR_ACCENT_TEXT).bg(COLOR_ACCENT)
        } else {
            Style::default()
        });
        frame.render_widget(&field.input, *area);
    }
    let advice = if draft.requires_inspection {
        "Write failed. Your input is retained. F5 inspects current saved state before Ctrl-s can retry."
    } else {
        match &draft.kind {
            DraftKind::Metadata { .. } => {
                "Only changed fields are saved. Empty tags, blockers, or group and 'none' tiers clear their values. Enter in Blocked by selects tasks across projects; Enter in Group lists this project's groups, and new paths create groups. A followup folds under its blocker; an independent task keeps its own row."
            }
            DraftKind::Export { references } => references,
            _ => "Tab changes fields · Ctrl-s saves · Esc returns.",
        }
    };
    let advice = if app.notice.is_error() {
        app.notice.text.as_str()
    } else {
        advice
    };
    frame.render_widget(
        Paragraph::new(clean(advice))
            .fg(if app.notice.is_error() {
                COLOR_ALERT
            } else {
                COLOR_MUTED
            })
            .wrap(Wrap { trim: false }),
        advice_area,
    );
}

fn render_tier_picker(frame: &mut Frame, bounds: Rect, app: &mut App) {
    let Some(draft) = &app.draft else {
        return;
    };
    let area = bounds.centered(Constraint::Length(38), Constraint::Length(7));
    frame.render_widget(Clear, area);
    let block = panel(format!(" {} ", draft.title()));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let selected = TIERS
        .iter()
        .position(|tier| *tier == draft.fields[0].text())
        .unwrap_or(0);
    let start = selected.saturating_sub(usize::from(inner.height).saturating_sub(1));
    for ((index, tier), y) in TIERS
        .iter()
        .enumerate()
        .skip(start)
        .zip(inner.y..inner.bottom())
    {
        let target = Rect::new(inner.x, y, inner.width, 1);
        let style = if index == selected {
            Style::new().fg(COLOR_ACCENT_TEXT).bg(COLOR_ACCENT)
        } else {
            Style::new().fg(COLOR_EMPHASIS)
        };
        let suffix = if index == 0
            && matches!(
                draft.kind,
                DraftKind::Tier {
                    field: TierField::Priority,
                    ..
                }
            ) {
            " (use default)"
        } else {
            ""
        };
        frame.render_widget(
            Paragraph::new(format!(
                " {} {index}  {tier}{suffix}",
                if index == selected { "›" } else { " " }
            ))
            .style(style),
            target,
        );
        if !draft.requires_inspection {
            app.mouse_targets
                .push((target, MouseAction::SelectTier(index)));
        }
    }
}

fn render_dialog(
    frame: &mut Frame,
    bounds: Rect,
    arrangement: PaneArrangement,
    dialog: &mut Dialog,
    projects: &[crate::browser::Project],
    keymap: &Keymap,
    mouse_targets: &mut Vec<(Rect, MouseAction)>,
) {
    let area = match dialog {
        Dialog::Actions { anchor, .. } => action_menu_area(bounds, *anchor),
        _ => popup(bounds, arrangement.popup_width_percent(76), 80),
    };
    frame.render_widget(Clear, area);
    match dialog {
        Dialog::Help { scroll } => {
            let help = help_text(keymap);
            *scroll = (*scroll).min(help.lines().count().saturating_sub(1));
            render_scrolled_text(
                frame,
                area,
                " Keyboard · Enter/Esc returns ",
                &help,
                *scroll,
            );
        }
        Dialog::Inspection {
            current, scroll, ..
        } => render_scrolled_text(
            frame,
            area,
            " Saved state · ↑↓ scroll · Enter accepts · Esc returns ",
            current,
            *scroll,
        ),
        Dialog::Actions { id, state, .. } => render_action_menu(
            frame,
            area,
            format!(" Actions · {id} "),
            state,
            mouse_targets,
        ),
        Dialog::Projects { purpose, selected } => {
            let mut rows = Vec::new();
            if matches!(purpose, ProjectPurpose::Browse) {
                rows.push(ListItem::new("all active projects"));
            }
            rows.extend(projects.iter().map(|project| {
                ListItem::new(format!("{}  {}", project.id, clean(&project.title)))
            }));
            render_list(
                frame,
                area,
                " Project · Enter selects · Esc returns ".into(),
                rows,
                &mut ListState::default().with_selected(Some(*selected)),
            );
        }
        Dialog::Groups(picker) => render_group_picker(frame, area, picker),
        Dialog::Grouping(_) => {}
        Dialog::Blockers(picker) => render_blocker_picker(frame, area, picker),
    }
}

fn render_blocker_picker(frame: &mut Frame, area: Rect, picker: &mut BlockerPicker) {
    let [search, list, selected] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(2),
        Constraint::Length(3),
    ])
    .areas(area);
    picker.query.set_block(panel(" Search all projects "));
    picker.query.set_cursor_line_style(Style::default());
    frame.render_widget(&picker.query, search);
    let rows = picker
        .visible()
        .iter()
        .map(|index| {
            let candidate = &picker.candidates[*index];
            ListItem::new(format!(
                "{} {} [{}] {}",
                if picker.marked.contains(&candidate.id) {
                    "[x]"
                } else {
                    "[ ]"
                },
                candidate.id,
                candidate.status,
                clean(&candidate.title)
            ))
        })
        .collect();
    render_list(
        frame,
        list,
        " Blocked by · Space marks · Enter applies ".into(),
        rows,
        &mut ListState::default().with_selected(Some(picker.selected)),
    );
    frame.render_widget(
        Paragraph::new(
            picker
                .marked
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", "),
        )
        .wrap(Wrap { trim: true })
        .fg(COLOR_EMPHASIS)
        .block(panel(" Selected · Ctrl-u clears ")),
        selected,
    );
}

fn render_group_picker(frame: &mut Frame, area: Rect, picker: &mut GroupPicker) {
    let [search, list] = Layout::vertical([Constraint::Length(3), Constraint::Min(2)]).areas(area);
    picker.query.set_block(panel(" Group path "));
    picker.query.set_cursor_line_style(Style::default());
    frame.render_widget(&picker.query, search);
    let rows = picker
        .choices()
        .into_iter()
        .map(|choice| match choice {
            GroupChoice::New(path) => ListItem::new(Line::from(vec![
                "new  ".fg(COLOR_EMPHASIS),
                Span::raw(clean(&path)),
            ])),
            GroupChoice::Existing(path) => ListItem::new(clean(path)),
        })
        .collect();
    render_list(
        frame,
        list,
        " Groups · Enter applies · empty ungroups ".into(),
        rows,
        &mut ListState::default().with_selected(Some(picker.selected)),
    );
}

fn action_menu_area(bounds: Rect, anchor: Option<Position>) -> Rect {
    let width = 36;
    let height = u16::try_from(TaskAction::ALL.len() + 2).unwrap_or(bounds.height);
    anchor.map_or_else(
        || bounds.centered(Constraint::Length(width), Constraint::Length(height)),
        |position| Rect::new(position.x, position.y, width, height).clamp(bounds),
    )
}

fn render_action_menu(
    frame: &mut Frame,
    area: Rect,
    title: String,
    state: &mut ListState,
    mouse_targets: &mut Vec<(Rect, MouseAction)>,
) {
    let rows = TaskAction::ALL
        .iter()
        .map(|action| ListItem::new(action.label()))
        .collect();
    render_list(frame, area, title, rows, state);
    mouse_targets.push((area, MouseAction::ActionMenu));
    let inner = panel("").inner(area);
    for (index, y) in (state.offset()..TaskAction::ALL.len()).zip(inner.y..inner.bottom()) {
        mouse_targets.push((
            Rect::new(inner.x, y, inner.width, 1),
            MouseAction::SelectAction(index),
        ));
    }
}

fn render_scrolled_text(frame: &mut Frame, area: Rect, title: &str, text: &str, scroll: usize) {
    let lines = text
        .lines()
        .skip(scroll)
        .take(usize::from(area.height))
        .map(|line| clean_truncated(line, usize::from(area.width) * 4))
        .collect::<Vec<_>>()
        .join("\n");
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(panel(title)),
        area,
    );
}

fn render_confirmation(frame: &mut Frame, bounds: Rect, app: &App) {
    let Some(confirmation) = &app.confirmation else {
        return;
    };
    let area = popup(bounds, app.arrangement.popup_width_percent(76), 65);
    frame.render_widget(Clear, area);
    let block = panel(format!(" {} ", clean(&confirmation.question.title)))
        .border_style(Style::new().fg(COLOR_ALERT));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [details, buttons] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(2)]).areas(inner);
    frame.render_widget(
        Paragraph::new(
            confirmation
                .question
                .lines
                .iter()
                .map(|line| clean(line))
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .wrap(Wrap { trim: false })
        .scroll((confirmation.scroll, 0)),
        details,
    );
    let choices = [false, true].map(|affirmative| {
        let label = if affirmative { " Yes " } else { " No · keep " };
        if affirmative == confirmation.affirmative {
            label.fg(COLOR_ACCENT_TEXT).bg(COLOR_ACCENT).bold()
        } else {
            label.fg(COLOR_MUTED)
        }
    });
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            choices[0].clone(),
            Span::raw("  "),
            choices[1].clone(),
            "  Enter answers · Esc cancels".fg(COLOR_MUTED),
        ])),
        buttons,
    );
}

fn render_list(
    frame: &mut Frame,
    area: Rect,
    title: String,
    rows: Vec<ListItem<'_>>,
    state: &mut ListState,
) {
    frame.render_stateful_widget(
        List::new(rows)
            .block(panel(title))
            .highlight_style(focus_style()),
        area,
        state,
    );
}

fn record_color(record: &Record) -> Color {
    if record.running.is_some() {
        let color = record.running_color;
        return Color::Rgb(color.red(), color.green(), color.blue());
    }
    match record.status_label() {
        "done" | "verified note" => Color::Rgb(0xa3, 0xe6, 0x35),
        "cancelled" => COLOR_ALERT,
        "backlog" => COLOR_EMPHASIS,
        _ => Color::Rgb(0x64, 0x95, 0xed),
    }
}

fn panel(title: impl Into<String>) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(COLOR_MUTED))
        .title(title.into().fg(COLOR_ACCENT).bold())
}

fn popup(area: Rect, width: u16, height: u16) -> Rect {
    let [_, center, _] = Layout::vertical([
        Constraint::Percentage((100 - height) / 2),
        Constraint::Percentage(height),
        Constraint::Min(0),
    ])
    .areas(area);
    let [_, center, _] = Layout::horizontal([
        Constraint::Percentage((100 - width) / 2),
        Constraint::Percentage(width),
        Constraint::Min(0),
    ])
    .areas(center);
    center
}

fn clean(text: &str) -> String {
    clean_truncated(text, usize::MAX)
}

fn clean_truncated(text: &str, chars_max: usize) -> String {
    text.chars()
        .take(chars_max)
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::{
        app::{Effect, Pending},
        backend::{Question, Work},
        browser::{ListTree, RecordId},
        draft::{Draft, Mutation},
        test_support::{app, task_target},
    };

    fn click(area: Rect) -> MouseEvent {
        mouse(area, MouseEventKind::Down(MouseButton::Left))
    }

    fn mouse(area: Rect, kind: MouseEventKind) -> MouseEvent {
        MouseEvent {
            kind,
            column: area.x,
            row: area.y,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn app_with_tasks() -> App {
        let mut app = app();
        let template = app.browser.records[0].clone();
        app.browser.records = (1..=30)
            .map(|number| {
                let mut record = template.clone();
                record.id = RecordId::Task(format!("PWF-{number:04}").parse().unwrap());
                record.set_body("- Search saved Markdown\n".repeat(50));
                record
            })
            .collect();
        app.browser.tree = ListTree::flat(app.browser.records.len());
        app.browser.refilter();
        app
    }

    #[test]
    fn guide_and_footer_follow_the_configured_keys() {
        use pwf_client::key_bindings::KeyBindings;

        let mut app = app();
        let help = help_text(&app.keymap);
        assert!(help.contains("↑ k f  "), "{help}");
        assert!(help.contains("R F5  "), "{help}");
        app.keymap = Keymap::new(&KeyBindings {
            keys_by_action: [
                ("status".to_string(), vec!["ctrl-s".to_string()]),
                ("help".to_string(), Vec::new()),
            ]
            .into(),
        })
        .unwrap();
        assert!(help_text(&app.keymap).contains("(unbound)"));
        let keys = footer_keys(&app)
            .iter()
            .map(|hint| (hint.keys_text(app.arrangement), hint.label))
            .collect::<Vec<_>>();
        assert!(keys.contains(&("ctrl-s".to_string(), "status")), "{keys:?}");
        assert_eq!(keys.last(), Some(&("q".to_string(), "quit")));
    }

    #[test]
    fn running_tasks_mark_their_gutter_and_name_their_agent_in_the_preview() {
        let mut app = app_with_tasks();
        for record in &mut app.browser.records[..2] {
            record.running = Some("claude@desktop".to_string());
            record.metadata = vec![(
                "running".into(),
                "claude@desktop since 17/10/2026 15:53".into(),
            )];
        }
        app.browser.toggle_reference();
        app.browser.refilter();
        let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let screen = screen_text(&terminal);
        let rows = screen.lines().collect::<Vec<_>>();
        assert!(rows[1].starts_with("+  PWF-0001 "), "{screen}");
        assert!(rows[2].starts_with("●  PWF-0002 "), "{screen}");
        let list = rows[2].chars().take(58).collect::<String>();
        assert!(!list.contains("claude"), "{list}");
        assert_eq!(
            terminal.backend().buffer()[(0, 2)].fg,
            record_color(&app.browser.records[1])
        );
        assert!(
            rows[2].contains("running claude@desktop since 17/10/2026 15:53"),
            "{screen}"
        );
    }

    #[test]
    fn folded_rows_show_counts_group_stripes_and_faint_italic_blocked_tasks() {
        use ratatui::style::Modifier;

        let mut app = app();
        app.browser.replace(crate::test_support::folded_snapshot());
        let mut terminal = Terminal::new(TestBackend::new(140, 12)).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let screen = screen_text(&terminal);
        let rows = screen.lines().collect::<Vec<_>>();
        assert!(
            rows[1].starts_with(" ⏵ release_prep 2  FOO-0012 FOO-0012 title"),
            "{screen}"
        );
        assert!(
            rows[2].starts_with(" ⏵ FOO-0003  FOO-0003 title +1"),
            "{screen}"
        );
        assert!(
            rows[3].starts_with("   FOO-0005  FOO-0005 title"),
            "{screen}"
        );
        assert!(screen.contains("5 records"), "{screen}");
        app.handle_key(KeyCode::Down.into());
        app.handle_key(KeyCode::Right.into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let screen = screen_text(&terminal);
        let rows = screen.lines().collect::<Vec<_>>();
        assert!(
            rows[2].starts_with(" ⏷ FOO-0003  FOO-0003 title"),
            "{screen}"
        );
        assert!(
            rows[3].starts_with("     FOO-0004  FOO-0004 title"),
            "{screen}"
        );
        let buffer = terminal.backend().buffer();
        let release_prep = group_color("release_prep");
        assert_eq!(buffer[(1, 1)].fg, release_prep);
        assert_eq!(buffer[(3, 1)].fg, release_prep);
        let faint_italic = Modifier::DIM | Modifier::ITALIC;
        assert!(buffer[(5, 3)].modifier.contains(faint_italic));
        assert!(buffer[(15, 3)].modifier.contains(faint_italic));
        assert!(!buffer[(5, 4)].modifier.contains(Modifier::DIM));

        app.handle_key(KeyCode::Up.into());
        app.handle_key(KeyCode::Right.into());
        app.handle_key(KeyCode::Down.into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let screen = screen_text(&terminal);
        let rows = screen.lines().collect::<Vec<_>>();
        assert!(rows[1].starts_with(" ⏷ release_prep 2"), "{screen}");
        assert!(rows[3].starts_with(" ▎   FOO-0013 "), "{screen}");
        assert_eq!(terminal.backend().buffer()[(1, 3)].fg, release_prep);
    }

    #[test]
    fn wheel_routes_to_the_pointed_pane_and_preserves_modal_focus() {
        let mut app = app_with_tasks();
        let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let records = app
            .mouse_targets
            .iter()
            .find_map(|(area, action)| {
                matches!(action, MouseAction::ScrollRecords).then_some(*area)
            })
            .unwrap();
        let preview = app
            .mouse_targets
            .iter()
            .find_map(|(area, action)| {
                matches!(action, MouseAction::ScrollPreview).then_some(*area)
            })
            .unwrap();
        for _ in 0..12 {
            assert!(
                app.handle_mouse(mouse(records, MouseEventKind::ScrollDown))
                    .1
                    .is_none()
            );
        }
        assert_eq!(app.browser.selected, 29);
        for _ in 0..12 {
            app.handle_mouse(mouse(records, MouseEventKind::ScrollUp));
        }
        assert_eq!(app.browser.selected, 0);
        for _ in 0..2 {
            assert!(
                app.handle_mouse(mouse(preview, MouseEventKind::ScrollDown))
                    .0
            );
        }
        assert_eq!(app.browser.selected, 0);
        assert_eq!(app.browser.preview_scroll, 6);
        app.handle_mouse(mouse(preview, MouseEventKind::ScrollUp));
        assert_eq!(app.browser.preview_scroll, 3);

        for blocked in 0..4 {
            match blocked {
                0 => {
                    app.pending = Some(Pending {
                        id: 1,
                        writes: true,
                    });
                }
                1 => app.draft = Some(Draft::tier(task_target(), TierField::Priority)),
                2 => app.dialog = Some(Dialog::Help { scroll: 0 }),
                _ => app.ask_server(Question {
                    title: "Delete?".into(),
                    lines: Vec::new(),
                }),
            }
            for kind in [
                MouseEventKind::ScrollDown,
                MouseEventKind::Down(MouseButton::Right),
            ] {
                let (changed, effect) = app.handle_mouse(mouse(records, kind));
                assert!(!changed);
                assert!(effect.is_none());
            }
            assert_eq!(app.browser.selected, 0);
            assert_eq!(app.browser.preview_scroll, 3);
            app.pending = None;
            app.draft = None;
            app.dialog = None;
            app.confirmation = None;
        }
    }

    #[test]
    fn record_clicks_match_drawn_rows_after_scrolling_and_content_search() {
        for (width, height) in [(140, 40), (80, 30), (45, 30), (24, 24)] {
            let mut app = app_with_tasks();
            app.handle_key(KeyEvent::new(KeyCode::Char('F'), KeyModifiers::SHIFT));
            app.handle_key(KeyCode::Char('/').into());
            app.paste("saved");
            app.browser.move_selection(24);
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            let targets = app
                .mouse_targets
                .iter()
                .filter_map(|(area, action)| match action {
                    MouseAction::Row {
                        row,
                        tap: RowTap::Select | RowTap::OpenDetails,
                    } => Some((*area, app.browser.row_record(*row).id.clone())),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_ne!(targets.len(), 0);
            for (area, id) in &targets {
                let row = (area.x..area.right())
                    .map(|x| terminal.backend().buffer()[(x, area.y)].symbol())
                    .collect::<String>();
                assert!(row.contains(id.as_str()), "{width}x{height}: {row:?}");
                // A compact title can wrap above its snippet row, and the last item can be cut.
                assert!(
                    area.height >= 2 || area.bottom() == height - 1,
                    "{width}x{height}: {area:?}"
                );
            }
            let (area, id) = &targets[0];
            let snippet = Rect::new(area.right() - 1, area.y + 1, 1, 1);
            let (changed, effect) =
                app.handle_mouse(mouse(snippet, MouseEventKind::Down(MouseButton::Right)));
            assert!(changed);
            assert!(effect.is_none());
            assert_eq!(&app.browser.current().unwrap().id, id);
            assert!(
                matches!(&app.dialog, Some(Dialog::Actions { id: task, .. }) if Some(task) == id.task())
            );
            assert!(!app.browser.searching);
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            for (target, _) in &app.mouse_targets {
                assert_eq!(
                    target.intersection(Rect::new(0, 1, width, height - 2)),
                    *target
                );
            }
        }
        let mut app = app();
        let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let note = app
            .mouse_targets
            .iter()
            .find_map(|(area, action)| {
                matches!(action, MouseAction::Row { row, .. } if app.browser.row_record(*row).id.task().is_none())
                    .then_some(*area)
            })
            .unwrap();
        let (changed, effect) = app.handle_mouse(click(note));
        assert!(changed);
        assert!(effect.is_none());
        assert!(app.browser.current().unwrap().id.task().is_none());
        assert!(app.dialog.is_none());
    }

    #[test]
    fn context_menu_scrolls_clicks_and_dismisses_without_clicking_through() {
        for (width, height) in [(140, 40), (45, 30), (24, 14), (12, 5), (1, 1)] {
            let mut app = app();
            app.handle_key(KeyCode::Char('o').into());
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            let menu = app.mouse_targets[0].0;
            assert_eq!(menu.intersection(Rect::new(0, 0, width, height)), menu);
            if menu.height < 3 {
                app.handle_key(KeyCode::Esc.into());
                assert!(app.dialog.is_none());
                continue;
            }
            for _ in 0..TaskAction::ALL.len() {
                app.handle_mouse(mouse(menu, MouseEventKind::ScrollDown));
            }
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            let delete = app
                .mouse_targets
                .iter()
                .find_map(|(area, action)| {
                    matches!(action, MouseAction::SelectAction(index) if TaskAction::ALL[*index] == TaskAction::Delete).then_some(*area)
                })
                .unwrap();
            assert_eq!(
                terminal.backend().buffer()[(delete.x, delete.y)].symbol(),
                "D"
            );
            assert!(
                matches!(app.handle_mouse(click(delete)).1, Some(Effect::Work(Work::Action { id, action: TaskAction::Delete })) if id.as_ref() == "PWF-0007")
            );
            assert!(app.dialog.is_none());
        }

        let mut app = app();
        let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
        app.handle_key(KeyCode::Char('o').into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let priority = app
            .mouse_targets
            .iter()
            .find_map(|(area, action)| {
                matches!(action, MouseAction::SelectAction(1)).then_some(*area)
            })
            .unwrap();
        assert!(app.handle_mouse(mouse(priority, MouseEventKind::Moved)).0);
        assert!(!app.handle_mouse(mouse(priority, MouseEventKind::Moved)).0);
        assert!(matches!(
            app.handle_key(KeyCode::Enter.into()),
            Some(Effect::Work(Work::Action {
                action: TaskAction::Tier(TierField::Priority),
                ..
            }))
        ));
        app.handle_key(KeyCode::Char('o').into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let (changed, effect) = app.handle_mouse(click(Rect::new(0, 0, 1, 1)));
        assert!(changed);
        assert!(effect.is_none());
        assert!(app.dialog.is_none());
        assert_eq!(app.browser.selected, 0);
    }

    #[test]
    fn sidebar_and_picker_clicks_follow_rendered_geometry_and_modal_focus() {
        let mut app = app();
        app.browser.records[0].title = "Long task title ".repeat(40);
        app.browser.preview_scroll = 20;
        app.compact_pane = CompactPane::Details;
        let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
        for (width, height) in [(140, 40), (80, 30), (45, 30), (24, 10)] {
            terminal.backend_mut().resize(width, height);
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            let targets = app
                .mouse_targets
                .iter()
                .filter(|(_, action)| {
                    !matches!(
                        action,
                        MouseAction::ScrollRecords | MouseAction::ScrollPreview
                    )
                })
                .cloned()
                .collect::<Vec<_>>();
            for (index, (area, _)) in targets.iter().enumerate() {
                assert_eq!(area.intersection(Rect::new(0, 0, width, height)), *area);
                assert!(
                    targets
                        .iter()
                        .skip(index + 1)
                        .all(|(other, _)| !area.intersects(*other))
                );
            }
            let Some((effort, _)) = targets.iter().find(|(_, action)| {
                matches!(
                    action,
                    MouseAction::EditTier {
                        field: TierField::Effort,
                        ..
                    }
                )
            }) else {
                assert!(height < 30);
                continue;
            };
            assert_eq!(
                terminal.backend().buffer()[(effort.x, effort.y)].symbol(),
                "e"
            );
            assert!(matches!(
                app.handle_mouse(click(*effort)).1,
                Some(Effect::Work(Work::Action {
                    action: TaskAction::Tier(TierField::Effort),
                    ..
                }))
            ));
            app.draft = Some(Draft::tier(task_target(), TierField::Effort));
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            let choice = app
                .mouse_targets
                .iter()
                .find_map(|(area, action)| {
                    matches!(action, MouseAction::SelectTier(0)).then_some(*area)
                })
                .unwrap();
            assert!(
                matches!(app.handle_mouse(click(choice)).1, Some(Effect::Work(Work::Submit(Mutation::UpdateTask(edit)))) if edit.effort.is_none() && edit.priority == edit.target.priority)
            );
            app.draft = None;

            app.handle_key(KeyCode::Char('?').into());
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            assert_eq!(app.mouse_targets.len(), 0);
            assert!(app.handle_mouse(click(*effort)).1.is_none());
            app.handle_key(KeyCode::Esc.into());
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            app.handle_key(KeyCode::Down.into());
            assert!(app.handle_mouse(click(*effort)).1.is_none());
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            assert!(
                !app.mouse_targets
                    .iter()
                    .any(|(_, action)| matches!(action, MouseAction::EditTier { .. })),
                "notes have no task controls"
            );
            app.handle_key(KeyCode::Up.into());
        }
    }

    #[test]
    fn preview_pins_its_heading_and_scrolls_reflowed_body_rows() {
        for (width, height) in [(80, 16), (40, 24)] {
            let mut app = app();
            app.records_hidden = true;
            app.compact_pane = CompactPane::Details;
            let indent = if width > COMPACT_WIDTH_MAX { " " } else { "" };
            let column = u16::try_from(indent.len()).unwrap();
            app.browser.records[0].metadata = vec![("created".into(), "17/10/2026 15:45".into())];
            app.browser.records[0].diagnostic = Some("preview warning".into());
            app.browser.records[0].set_body(format!(
                "## Heading\n- bullet\n  joined\n\nplain\ttext\nmore{}\n\nlast",
                "\n\nfiller".repeat(8)
            ));
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            let screen = screen_text(&terminal);
            let rows = screen.lines().map(str::trim_end).collect::<Vec<_>>();
            let heading = rows
                .iter()
                .position(|row| row.ends_with("## Heading"))
                .unwrap();
            assert_eq!(
                rows[1],
                format!("{indent}PWF-0007  Build the picker"),
                "{screen}"
            );
            assert!(rows[2].contains("priority none"), "{screen}");
            assert!(screen.contains("preview warning"), "{screen}");
            assert!(screen.contains("/tasks/PWF-0007.md"), "{screen}");
            assert_eq!(
                &rows[heading..heading + 4],
                ["## Heading", "- bullet joined", "", "plain text more"].map(|row| {
                    if row.is_empty() {
                        String::new()
                    } else {
                        format!("{indent}{row}")
                    }
                }),
                "{screen}"
            );
            let buffer = terminal.backend().buffer();
            let y = u16::try_from(heading).unwrap();
            assert_eq!(buffer[(column, y)].fg, COLOR_EMPHASIS);
            assert_eq!(buffer[(column, y + 1)].fg, COLOR_EMPHASIS);
            assert_eq!(buffer[(column + 2, y + 1)].fg, Color::Reset);

            app.browser.scroll_preview(3);
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            let screen = screen_text(&terminal);
            let rows = screen.lines().map(str::trim_end).collect::<Vec<_>>();
            assert_eq!(
                rows[1],
                format!("{indent}PWF-0007  Build the picker"),
                "{screen}"
            );
            assert_eq!(
                rows[heading],
                format!("{indent}plain text more"),
                "{screen}"
            );
            app.browser.scroll_preview(isize::MAX);
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            assert_eq!(app.browser.preview_scroll, app.browser.preview_scroll_max);
            let screen = screen_text(&terminal);
            let rows = screen.lines().map(str::trim_end).collect::<Vec<_>>();
            assert_eq!(
                rows[usize::from(height) - 2],
                format!("{indent}last"),
                "{screen}"
            );

            app.browser.search_mode = crate::browser::SearchMode::Contents;
            app.browser.query = ratatui_textarea::TextArea::from(["last"]);
            app.browser.refilter();
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            let screen = screen_text(&terminal);
            assert!(
                screen
                    .lines()
                    .any(|row| row.trim_end() == format!("{indent}last")),
                "{screen}"
            );
        }
    }

    #[test]
    fn layouts_stack_below_one_hundred_columns_and_hide_the_list_on_request() {
        let mut app = app_with_tasks();
        let mut terminal = Terminal::new(TestBackend::new(100, 40)).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let target = |app: &App, wanted: fn(&MouseAction) -> bool| {
            app.mouse_targets
                .iter()
                .find_map(|(area, action)| wanted(action).then_some(*area))
                .unwrap()
        };
        let records = target(&app, |action| matches!(action, MouseAction::ScrollRecords));
        let preview = target(&app, |action| matches!(action, MouseAction::ScrollPreview));
        assert_eq!(records, Rect::new(0, 1, 42, 38));
        assert_eq!(preview, Rect::new(43, 1, 57, 38));
        assert_eq!(terminal.backend().buffer()[(42, 1)].symbol(), "▶");
        assert_eq!(terminal.backend().buffer()[(42, 2)].symbol(), "│");

        terminal.backend_mut().resize(99, 40);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let records = target(&app, |action| matches!(action, MouseAction::ScrollRecords));
        let preview = target(&app, |action| matches!(action, MouseAction::ScrollPreview));
        assert_eq!(records, Rect::new(0, 1, 99, 12));
        assert_eq!(preview, Rect::new(0, 14, 99, 25));
        assert_eq!(terminal.backend().buffer()[(5, 13)].symbol(), "─");

        terminal.backend_mut().resize(240, 40);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let records = target(&app, |action| matches!(action, MouseAction::ScrollRecords));
        assert_eq!(records.width, 64);

        assert!(matches!(
            app.handle_key(KeyCode::Char('l').into()),
            Some(Effect::RememberRecordsHidden(true))
        ));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let preview = target(&app, |action| matches!(action, MouseAction::ScrollPreview));
        assert_eq!(preview, Rect::new(0, 1, 240, 38));
        assert!(
            !app.mouse_targets
                .iter()
                .any(|(_, action)| matches!(action, MouseAction::ScrollRecords))
        );
    }

    #[test]
    fn header_names_the_scope_filters_counts_and_search() {
        let mut app = app_with_tasks();
        app.browser.project_scope = ProjectScope::Project("PWF".parse().unwrap());
        app.browser.tasks_hidden = 8;
        app.feed = FeedState::Live;
        let mut terminal = Terminal::new(TestBackend::new(120, 20)).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let header = screen_text(&terminal).lines().next().unwrap().to_string();
        assert!(header.starts_with("PWF  active "), "{header}");
        assert!(header.ends_with("30 records  +8 hidden  live"), "{header}");

        app.handle_key(KeyCode::Char('/').into());
        app.paste("12");
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let header = screen_text(&terminal).lines().next().unwrap().to_string();
        assert!(header.starts_with("PWF  active  / 12"), "{header}");
        let counts = format!("{} of 30  +8 hidden  live", app.browser.visible.len());
        assert!(header.ends_with(&counts), "{header}");

        app.handle_key(KeyCode::Enter.into());
        app.handle_key(KeyCode::Tab.into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let header = screen_text(&terminal).lines().next().unwrap().to_string();
        assert!(header.starts_with("PWF  active  tasks  / 12"), "{header}");

        terminal.backend_mut().resize(24, 20);
        app.feed = FeedState::Stale {
            reason: "connection lost".into(),
        };
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let header = screen_text(&terminal).lines().next().unwrap().to_string();
        assert!(header.ends_with("STALE  r retries"), "{header}");
    }

    fn nvim_screen(lines: &[&str], cursor: (u64, u64)) -> NvimScreen {
        use rmpv::Value;
        let call = |name: &str, args: Vec<Value>| {
            Value::Array(vec![Value::from(name), Value::Array(args)])
        };
        let width = lines.iter().map(|line| line.len()).max().unwrap_or(0);
        let mut batches = vec![call(
            "grid_resize",
            vec![
                1.into(),
                u64::try_from(width).unwrap().into(),
                u64::try_from(lines.len()).unwrap().into(),
            ],
        )];
        for (row, line) in lines.iter().enumerate() {
            let cells = line
                .chars()
                .map(|character| Value::Array(vec![character.to_string().into()]))
                .collect();
            batches.push(call(
                "grid_line",
                vec![
                    1.into(),
                    u64::try_from(row).unwrap().into(),
                    0.into(),
                    Value::Array(cells),
                ],
            ));
        }
        batches.push(call(
            "grid_cursor_goto",
            vec![1.into(), cursor.0.into(), cursor.1.into()],
        ));
        let mut screen = NvimScreen::new();
        screen.apply_redraw(&batches);
        screen
    }

    fn screen_text(terminal: &Terminal<TestBackend>) -> String {
        let width = usize::from(terminal.backend().buffer().area.width);
        terminal
            .backend()
            .buffer()
            .content()
            .chunks(width)
            .map(|row| {
                row.iter()
                    .map(ratatui::buffer::Cell::symbol)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn hidden_record_list_gives_the_inline_editor_the_main_area() {
        let mut app = app();
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        assert!(matches!(
            app.handle_key(KeyCode::Char('l').into()),
            Some(Effect::RememberRecordsHidden(true))
        ));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let screen = screen_text(&terminal);
        assert!(!screen.contains("PWF-NOTE-0001"), "{screen}");
        assert!(screen.contains("l show list"), "{screen}");
        let preview = app
            .mouse_targets
            .iter()
            .find_map(|(area, action)| {
                matches!(action, MouseAction::ScrollPreview).then_some(*area)
            })
            .unwrap();
        assert_eq!(preview.width, 100);

        let id = app.browser.current().unwrap().id.clone();
        let nvim = nvim_screen(&["# Goals", "- edit inline"], (1, 2));
        app.inline_edit_started(id, std::sync::Arc::new(std::sync::Mutex::new(nvim)));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let area = app.editor_area;
        assert_eq!(area, Rect::new(0, 1, 100, 28));
        let buffer = terminal.backend().buffer();
        let row = |y| {
            (area.x..area.x + 13)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        };
        assert_eq!(row(area.y), "# Goals      ");
        assert_eq!(row(area.y + 1), "- edit inline");
        assert_eq!(
            terminal.get_cursor_position().unwrap(),
            Position::new(area.x + 2, area.y + 1)
        );
        let screen = screen_text(&terminal);
        let rows = screen.lines().collect::<Vec<_>>();
        assert!(rows[0].ends_with("editing PWF-0007"), "{screen}");
        assert!(rows[29].ends_with("ctrl-q normal: save/return"), "{screen}");

        app.inline_edit = None;
        assert!(matches!(
            app.handle_key(KeyCode::Char('/').into()),
            Some(Effect::RememberRecordsHidden(false))
        ));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(screen_text(&terminal).contains("PWF-NOTE-0001"));
        app.handle_key(KeyCode::Esc.into());
        assert!(app.handle_key(KeyCode::Char('/').into()).is_none());
    }

    #[test]
    fn footer_messages_take_one_row_at_phone_and_desktop_sizes() {
        for (width, height) in [(24, 10), (32, 12), (40, 18), (45, 18), (140, 40)] {
            let mut app = app();
            app.records_hidden = true;
            app.feed = FeedState::Live;
            let id = app.browser.current().unwrap().id.clone();
            app.inline_edit_started(
                id,
                std::sync::Arc::new(std::sync::Mutex::new(nvim_screen(&["# Goals"], (0, 0)))),
            );
            app.notify(
                "Draft retained.\nSaved state must be inspected. 界🙂 ".repeat(10),
                true,
            );
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            assert_eq!(app.editor_area, Rect::new(0, 1, width, height - 2));
            let screen = screen_text(&terminal);
            let rows = screen.lines().collect::<Vec<_>>();
            let footer = rows[usize::from(height - 1)];
            assert!(footer.starts_with("! Draft"), "{screen}");
            assert!(footer.contains('…'), "{screen}");
            assert!(
                footer.ends_with(if width < 60 {
                    "…  ctrl-q"
                } else {
                    "ctrl-q normal: save/return"
                }),
                "{screen}"
            );
            assert_eq!(terminal.backend().buffer()[(0, height - 1)].fg, COLOR_ALERT);
            assert!(rows[0].ends_with("editing PWF-0007"), "{screen}");
        }
    }

    #[test]
    fn message_details_scroll_wrapped_text_and_restore_the_inline_editor() {
        let mut app = app();
        app.records_hidden = true;
        let id = app.browser.current().unwrap().id.clone();
        app.inline_edit_started(
            id,
            std::sync::Arc::new(std::sync::Mutex::new(nvim_screen(&["# Goals"], (0, 0)))),
        );
        app.notify(
            format!("{}End of message", "Retained editor input. ".repeat(50)),
            true,
        );
        let mut terminal = Terminal::new(TestBackend::new(45, 18)).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let (changed, effect) = app.handle_mouse(click(app.notice_area));
        assert!(changed);
        assert!(effect.is_none());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(screen_text(&terminal).contains(" Error "));
        assert!(app.notice.details.as_ref().unwrap().scroll_max > 0);
        assert!(app.handle_key(KeyCode::Char('x').into()).is_none());
        assert!(app.paste("Do not send this to nvim").is_none());
        app.handle_key(KeyCode::End.into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let screen = screen_text(&terminal);
        assert!(screen.contains("message"), "{screen}");
        app.handle_mouse(mouse(app.notice_area, MouseEventKind::ScrollUp));
        let details = app.notice.details.as_ref().unwrap();
        assert_eq!(details.scroll, details.scroll_max - 1);
        terminal.backend_mut().resize(140, 40);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let details = app.notice.details.as_ref().unwrap();
        assert_eq!(details.scroll, 0);
        assert_eq!(details.scroll_max, 0);
        app.handle_key(KeyCode::Esc.into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(app.notice.details.is_none());
        assert!(app.inline_edit.is_some());
        assert_eq!(terminal.get_cursor_position().unwrap(), Position::new(0, 1));
        assert!(matches!(
            app.handle_key(KeyCode::Char('x').into()),
            Some(Effect::EditorInput(_))
        ));
    }

    #[test]
    fn message_details_preserve_drafts_dialogs_and_pending_confirmations() {
        for mode in 0..3 {
            let mut app = app();
            match mode {
                0 => app.draft = Some(Draft::tier(task_target(), TierField::Priority)),
                1 => app.dialog = Some(Dialog::Help { scroll: 2 }),
                _ => {
                    app.pending = Some(Pending {
                        id: 1,
                        writes: true,
                    });
                    app.ask_server(Question {
                        title: "Delete?".into(),
                        lines: Vec::new(),
                    });
                }
            }
            let mut terminal = Terminal::new(TestBackend::new(45, 18)).unwrap();
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            assert!(app.handle_mouse(click(app.notice_area)).0);
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            assert!(app.handle_key(KeyCode::Enter.into()).is_none());
            match mode {
                0 => assert!(app.draft.is_some()),
                1 => assert!(matches!(app.dialog, Some(Dialog::Help { scroll: 2 }))),
                _ => {
                    assert!(app.pending.is_some());
                    assert!(!app.confirmation.as_ref().unwrap().affirmative);
                }
            }
        }
        let mut app = app();
        app.handle_key(KeyCode::Char('!').into());
        assert!(app.notice.details.is_some());
        app.handle_mouse(click(Rect::new(0, 0, 1, 1)));
        assert!(app.notice.details.is_none());
    }

    #[test]
    fn compact_footer_keeps_staleness_and_draft_recovery_visible() {
        let mut app = app();
        app.feed = FeedState::Stale {
            reason: "connection lost".into(),
        };
        let mut draft = Draft::tier(task_target(), TierField::Priority);
        draft.requires_inspection = true;
        app.draft = Some(draft);
        for width in [24, 32, 40, 45] {
            let mut terminal = Terminal::new(TestBackend::new(width, 18)).unwrap();
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            let screen = screen_text(&terminal);
            let rows = screen.lines().collect::<Vec<_>>();
            assert!(rows[0].ends_with("STALE  r retries"), "{screen}");
            assert!(rows[17].ends_with("F5 inspect saved state"), "{screen}");
        }
    }

    #[test]
    fn borderless_panes_render_focus_at_wide_and_narrow_sizes() {
        for (width, height) in [(120, 36), (80, 30), (24, 10), (12, 5), (1, 1)] {
            let mut app = app();
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            if width < 80 {
                continue;
            }
            let screen = screen_text(&terminal);
            assert!(
                [
                    "PWF-NOTE-0001 Keyboard notes",
                    if width < 100 {
                        "──────────"
                    } else {
                        "▶ PWF-0007  Build the picker"
                    },
                ]
                .iter()
                .all(|text| screen.contains(text)),
                "{screen}"
            );
            assert!(!screen.contains('╭'), "{screen}");
            assert!(
                terminal
                    .backend()
                    .buffer()
                    .content()
                    .iter()
                    .any(|cell| cell.bg == COLOR_ACCENT)
            );
        }
    }

    /// The folded snapshot with phone-length titles: `release_prep` folds FOO-0012, whose task
    /// runs, and FOO-0013; FOO-0003's title outgrows three rows and folds FOO-0004.
    fn compact_app() -> App {
        let mut app = app();
        app.browser.replace(crate::test_support::folded_snapshot());
        let titles = [
            "gui: open the pwf and gtl TUIs in a project's context with per-tool controls",
            "core: serve every module on one socket",
            "Measure the render thread against the phase 1 baselines on both boxes after the \
             measurement freeze, then compare every frame time with the previous release",
            "git: cut inotify access delivery",
            "add excalidraw generation support for 'pwf task dag'",
        ];
        for (record, title) in app.browser.records.iter_mut().zip(titles) {
            record.title = title.into();
            record.set_body("- Search saved Markdown\n".repeat(80));
        }
        app.browser.records[0].running = Some("claude@gus".into());
        app.feed = FeedState::Live;
        app.notify(String::new(), false);
        app
    }

    fn draw_rows(terminal: &mut Terminal<TestBackend>, app: &mut App) -> Vec<String> {
        terminal.draw(|frame| render(frame, app)).unwrap();
        screen_text(terminal).lines().map(str::to_string).collect()
    }

    fn find_target(app: &App, wanted: impl Fn(&MouseAction) -> bool) -> Rect {
        app.mouse_targets
            .iter()
            .find_map(|(area, action)| wanted(action).then_some(*area))
            .unwrap()
    }

    fn row_target(app: &App, id: &str, wanted: fn(&MouseAction) -> Option<usize>) -> Rect {
        find_target(app, |action| {
            wanted(action).is_some_and(|row| app.browser.row_record(row).id.as_str() == id)
        })
    }

    fn open_row(action: &MouseAction) -> Option<usize> {
        match action {
            MouseAction::Row {
                row,
                tap: RowTap::OpenDetails,
            } => Some(*row),
            _ => None,
        }
    }

    fn toggle_fold(action: &MouseAction) -> Option<usize> {
        match action {
            MouseAction::Row {
                row,
                tap: RowTap::ToggleFold,
            } => Some(*row),
            _ => None,
        }
    }

    /// Clicks the first cell of `text` on the footer row.
    fn click_footer(
        terminal: &Terminal<TestBackend>,
        app: &mut App,
        text: &str,
    ) -> (bool, Option<Effect>) {
        let screen = screen_text(terminal);
        let footer = screen.lines().last().unwrap();
        let column = footer[..footer.find(text).unwrap()].chars().count();
        let row = terminal.backend().buffer().area.height - 1;
        app.handle_mouse(click(Rect::new(u16::try_from(column).unwrap(), row, 1, 1)))
    }

    /// The title rows of the item whose identifier starts `rows[first]` after the fold column,
    /// joined; continuation rows are blank up to the title column.
    fn compact_item_title(rows: &[String], first: usize) -> String {
        let title_column = 3 + COMPACT_ID_WIDTH;
        let tail = |row: &str| row.chars().skip(title_column).collect::<String>();
        std::iter::once(tail(&rows[first]))
            .chain(
                rows[first + 1..]
                    .iter()
                    .take_while(|row| {
                        !row.trim().is_empty()
                            && row.chars().take(title_column).all(|cell| cell == ' ')
                    })
                    .map(|row| tail(row)),
            )
            .map(|row| row.trim().to_string())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn compact_rows_wrap_titles_beside_their_ids_and_fold_groups_into_one_item() {
        for (width, height) in [(52, 38), (61, 40), (61, 19), (40, 20)] {
            let mut app = compact_app();
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let rows = draw_rows(&mut terminal, &mut app);
            let screen = rows.join("\n");
            assert_eq!(rows[1].trim_end(), " ⏵ release_prep 2", "{screen}");
            assert!(rows[2].starts_with("●  FOO-0012 gui: open"), "{screen}");
            assert_eq!(
                compact_item_title(&rows, 2),
                app.browser.records[0].title,
                "{screen}"
            );
            let blocker = rows
                .iter()
                .position(|row| row.starts_with(" ⏵ FOO-0003 Measure"))
                .unwrap();
            assert!(rows[blocker + 2].trim_end().ends_with("… +1"), "{screen}");
            assert!(rows[blocker + 3].starts_with("   FOO-0005 add"), "{screen}");
            let cut = compact_item_title(&rows, blocker);
            let shown = cut.trim_end_matches(" +1").trim_end_matches('…');
            assert!(
                app.browser.records[2].title.starts_with(shown),
                "{width}x{height}: {cut:?}"
            );
            let buffer = terminal.backend().buffer();
            let selection =
                (1..u16::try_from(blocker).unwrap()).flat_map(|y| [(0, y), (width - 1, y)]);
            for cell in selection {
                assert_eq!(buffer[cell].bg, COLOR_ACCENT, "{cell:?}\n{screen}");
            }
            let blocker_y = u16::try_from(blocker).unwrap();
            assert_ne!(buffer[(0, blocker_y)].bg, COLOR_ACCENT, "{screen}");
            assert!(
                rows[usize::from(height) - 1].starts_with("⏎ edit  / search  o actions  ? keys"),
                "{screen}"
            );

            app.browser.records[4].set_body(format!("zebra {}", "stripes ".repeat(20)));
            app.handle_key(KeyEvent::new(KeyCode::Char('F'), KeyModifiers::SHIFT));
            app.handle_key(KeyCode::Char('/').into());
            app.paste("zebra");
            app.handle_key(KeyCode::Enter.into());
            let rows = draw_rows(&mut terminal, &mut app);
            let screen = rows.join("\n");
            assert!(rows[1].starts_with("   FOO-0005 add"), "{screen}");
            let snippet = rows
                .iter()
                .position(|row| row.starts_with("   :1       zebra stripes"))
                .unwrap();
            assert!(rows[snippet].ends_with('…'), "{screen}");
            assert!(rows[snippet + 1].trim().is_empty(), "{screen}");
        }
    }

    #[test]
    fn compact_scrolling_keeps_the_selected_item_whole_near_the_middle() {
        let mut app = app_with_tasks();
        for record in app.browser.records.iter_mut().step_by(3) {
            record.title = "Measure the render thread against the phase 1 baselines on both \
                            boxes after the measurement freeze"
                .into();
        }
        let mut terminal = Terminal::new(TestBackend::new(61, 19)).unwrap();
        let list_rows = 17_usize;
        for selected in 0..30 {
            app.browser.selected = selected;
            draw_rows(&mut terminal, &mut app);
            let buffer = terminal.backend().buffer();
            let lit = (1..=17_u16)
                .filter(|y| buffer[(0, *y)].bg == COLOR_ACCENT)
                .map(usize::from)
                .collect::<Vec<_>>();
            let item_height = if selected % 3 == 0 { 3 } else { 1 };
            assert_eq!(lit.len(), item_height, "{selected}: {lit:?}");
            assert_eq!(lit[item_height - 1] - lit[0] + 1, item_height, "{selected}");
            let top = lit[0] - 1;
            let ideal = (list_rows - item_height) / 2;
            // Near either end the list fills the pane instead.
            if (3..23).contains(&selected) {
                assert!(
                    top.abs_diff(ideal) <= 2,
                    "{selected}: top {top}, ideal {ideal}"
                );
            }
        }
    }

    #[test]
    fn compact_details_fill_the_main_area_under_a_header_back_to_the_list() {
        let mut app = compact_app();
        let mut terminal = Terminal::new(TestBackend::new(61, 40)).unwrap();
        draw_rows(&mut terminal, &mut app);
        let task = row_target(&app, "FOO-0005", open_row);
        assert!(matches!(app.handle_mouse(click(task)), (true, None)));
        let rows = draw_rows(&mut terminal, &mut app);
        let screen = rows.join("\n");
        assert!(rows[0].starts_with("‹ list  FOO-0005 "), "{screen}");
        assert!(rows[0].ends_with("3 of 3  live"), "{screen}");
        assert_eq!(terminal.backend().buffer()[(0, 0)].fg, COLOR_ACCENT);
        assert!(rows[1].starts_with("FOO-0005  add excalidraw"), "{screen}");
        assert!(!screen.contains("release_prep"), "{screen}");
        assert!(
            rows[39].starts_with("⏎ edit  ← list  o actions  ? keys"),
            "{screen}"
        );
        let preview = find_target(&app, |action| matches!(action, MouseAction::ScrollPreview));
        assert_eq!(preview, Rect::new(0, 1, 61, 38));

        app.handle_key(KeyCode::Up.into());
        let rows = draw_rows(&mut terminal, &mut app);
        assert!(rows[0].starts_with("‹ list  FOO-0003 "), "{}", rows[0]);
        assert!(rows[0].ends_with("2 of 3  live"), "{}", rows[0]);
        app.handle_mouse(mouse(preview, MouseEventKind::ScrollDown));
        assert_eq!(app.browser.preview_scroll, 3);
        app.handle_key(KeyCode::PageDown.into());
        assert_eq!(app.browser.preview_scroll, 13);
        assert_eq!(app.browser.selected, 1);
        draw_rows(&mut terminal, &mut app);

        let back = find_target(&app, |action| matches!(action, MouseAction::ShowList));
        assert_eq!(back, Rect::new(0, 0, 6, 1));
        assert!(app.handle_mouse(click(back)).0);
        let rows = draw_rows(&mut terminal, &mut app);
        assert_eq!(
            rows[1].trim_end(),
            " ⏵ release_prep 2",
            "{}",
            rows.join("\n")
        );
        let list = find_target(&app, |action| matches!(action, MouseAction::ScrollRecords));
        app.handle_mouse(mouse(list, MouseEventKind::ScrollDown));
        assert_eq!(app.browser.selected, 2);
        assert_eq!(app.compact_pane, CompactPane::List);
    }

    #[test]
    fn compact_taps_toggle_folds_on_chevrons_and_group_lines() {
        let mut app = compact_app();
        let mut terminal = Terminal::new(TestBackend::new(52, 34)).unwrap();
        draw_rows(&mut terminal, &mut app);
        let group = row_target(&app, "FOO-0012", toggle_fold);
        assert_eq!(group, Rect::new(0, 1, 52, 1));
        assert!(app.handle_mouse(click(group)).0);
        let rows = draw_rows(&mut terminal, &mut app);
        assert_eq!(
            rows[1].trim_end(),
            " ⏷ release_prep 2",
            "{}",
            rows.join("\n")
        );
        assert!(
            rows[2].starts_with("●▎   FOO-0012 gui"),
            "{}",
            rows.join("\n")
        );
        app.handle_mouse(click(group));
        let rows = draw_rows(&mut terminal, &mut app);
        assert_eq!(
            rows[1].trim_end(),
            " ⏵ release_prep 2",
            "{}",
            rows.join("\n")
        );
        assert_eq!(app.compact_pane, CompactPane::List);

        let chevron = row_target(&app, "FOO-0003", toggle_fold);
        assert_eq!(chevron.width, 3);
        app.handle_mouse(click(chevron));
        let rows = draw_rows(&mut terminal, &mut app);
        assert!(
            rows.iter()
                .any(|row| row.starts_with(" ⏷ FOO-0003 Measure"))
        );
        assert!(rows.iter().any(|row| row.starts_with("     FOO-0004 git")));
        assert_eq!(app.compact_pane, CompactPane::List);

        let blocker = row_target(&app, "FOO-0003", open_row);
        app.handle_mouse(mouse(blocker, MouseEventKind::Down(MouseButton::Right)));
        assert!(
            matches!(&app.dialog, Some(Dialog::Actions { id, .. }) if id.as_ref() == "FOO-0003")
        );
        assert_eq!(app.compact_pane, CompactPane::List);
        app.handle_key(KeyCode::Esc.into());
        draw_rows(&mut terminal, &mut app);

        let representative = row_target(&app, "FOO-0012", open_row);
        assert_eq!(representative.y, 2);
        app.handle_mouse(click(representative));
        let rows = draw_rows(&mut terminal, &mut app);
        assert!(rows[0].starts_with("‹ list  FOO-0012 "), "{}", rows[0]);
    }

    #[test]
    fn compact_keys_switch_panes_without_remembering_the_list_choice() {
        let mut app = compact_app();
        let mut terminal = Terminal::new(TestBackend::new(61, 19)).unwrap();
        draw_rows(&mut terminal, &mut app);
        assert!(app.handle_key(KeyCode::Right.into()).is_none());
        assert_eq!(app.browser.visible.len(), 5);
        assert_eq!(app.compact_pane, CompactPane::List);
        app.handle_key(KeyCode::Right.into());
        assert_eq!(app.compact_pane, CompactPane::Details);
        app.handle_key(KeyCode::Left.into());
        assert_eq!(app.compact_pane, CompactPane::List);
        assert_eq!(app.browser.visible.len(), 5);
        app.handle_key(KeyCode::End.into());
        app.handle_key(KeyCode::Right.into());
        assert_eq!(app.compact_pane, CompactPane::Details);
        app.handle_key(KeyCode::Esc.into());
        assert_eq!(app.compact_pane, CompactPane::List);

        for pane in [CompactPane::Details, CompactPane::List] {
            assert!(app.handle_key(KeyCode::Char('l').into()).is_none());
            assert_eq!(app.compact_pane, pane);
        }
        assert!(!app.records_hidden);
        app.handle_key(KeyCode::Char('l').into());
        assert!(app.handle_key(KeyCode::Char('/').into()).is_none());
        assert!(app.browser.searching);
        assert_eq!(app.compact_pane, CompactPane::List);
        app.handle_key(KeyCode::Enter.into());

        app.handle_key(KeyCode::Char('l').into());
        let id = app.browser.current().unwrap().id.clone();
        assert!(matches!(
            app.handle_key(KeyCode::Enter.into()),
            Some(Effect::EditInline { id: edited, .. }) if edited == id
        ));
        let nvim = nvim_screen(&["# Goals"], (0, 0));
        app.inline_edit_started(id, std::sync::Arc::new(std::sync::Mutex::new(nvim)));
        let rows = draw_rows(&mut terminal, &mut app);
        assert_eq!(app.editor_area, Rect::new(0, 1, 61, 17));
        assert!(rows[0].ends_with("editing FOO-0005"), "{}", rows[0]);
        app.inline_edit_finished(None);
        let rows = draw_rows(&mut terminal, &mut app);
        assert!(rows[0].starts_with("‹ list  FOO-0005 "), "{}", rows[0]);

        terminal.backend_mut().resize(100, 19);
        draw_rows(&mut terminal, &mut app);
        assert!(matches!(
            app.handle_key(KeyCode::Char('l').into()),
            Some(Effect::RememberRecordsHidden(true))
        ));
    }

    #[test]
    fn footer_hint_taps_send_their_keys_in_every_arrangement() {
        let mut app = compact_app();
        let mut terminal = Terminal::new(TestBackend::new(61, 40)).unwrap();
        draw_rows(&mut terminal, &mut app);
        assert!(click_footer(&terminal, &mut app, "/ search").0);
        assert!(app.browser.searching);
        let rows = draw_rows(&mut terminal, &mut app);
        assert!(
            rows[39].starts_with("⏎ done  esc leave  ↑↓ move  ctrl-g IDs/contents"),
            "{}",
            rows[39]
        );
        click_footer(&terminal, &mut app, "⏎ done");
        assert!(!app.browser.searching);

        terminal.backend_mut().resize(140, 40);
        let rows = draw_rows(&mut terminal, &mut app);
        assert!(rows[39].ends_with("? keys"), "{}", rows[39]);
        click_footer(&terminal, &mut app, "? keys");
        assert!(matches!(app.dialog, Some(Dialog::Help { .. })));
        let rows = draw_rows(&mut terminal, &mut app);
        assert!(rows[39].ends_with("esc return"), "{}", rows[39]);
        click_footer(&terminal, &mut app, "esc return");
        assert!(app.dialog.is_none());
    }

    #[test]
    fn compact_dialogs_take_the_main_area_width_and_the_menu_keeps_its_size() {
        let mut app = compact_app();
        let mut terminal = Terminal::new(TestBackend::new(61, 40)).unwrap();
        app.handle_key(KeyCode::Char('?').into());
        let rows = draw_rows(&mut terminal, &mut app);
        let top = rows.iter().find(|row| row.contains('╭')).unwrap();
        assert!(top.starts_with('╭') && top.ends_with('╮'), "{top}");
        app.handle_key(KeyCode::Esc.into());
        app.handle_key(KeyCode::Char('o').into());
        let rows = draw_rows(&mut terminal, &mut app);
        let top = rows.iter().find(|row| row.contains('╭')).unwrap();
        assert_eq!(top.trim().chars().count(), 36, "{top}");
    }
}
