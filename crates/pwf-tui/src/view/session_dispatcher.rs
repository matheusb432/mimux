//! Draws the session dispatcher: the header with the search, a band with the command Enter runs,
//! the session choices, and the plan's warnings, the open tasks beside the highlighted one's
//! preview, and key hints.

use std::fmt::Write as _;

use crossterm::event::KeyCode;
use pwf_models::session::{AgentSelection, SESSION_TASKS_MAX, options::SessionSnippetOption};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Color, Style, Stylize as _},
    text::{Line, Span},
};
use unicode_width::UnicodeWidthStr as _;

use super::{
    COLOR_ACCENT, COLOR_ACCENT_TEXT, COLOR_ALERT, COLOR_EMPHASIS, COLOR_MUTED, COLOR_RULE,
    COMPACT_WIDTH_MAX, PreviewHeading, clean, inset, markdown::BodyLayout, record_color,
    truncate_to_width,
};
use crate::{
    browser::{ProjectScope, Record},
    session_dispatcher::{
        ChoiceTarget, Listing, MouseTarget, Picker, PlanOutcome, PlanWarning, TypedChoice,
    },
};

const COLOR_BAND: Color = Color::Rgb(0x26, 0x2b, 0x38);
const COLOR_MARKED_ROW: Color = Color::Rgb(0x3a, 0x30, 0x26);
/// A choice left at the settings' default.
const COLOR_CHIP: Color = Color::Rgb(0x34, 0x3a, 0x48);
/// A choice the user made, warm as marked rows are.
const COLOR_CHOSEN_CHIP: Color = COLOR_MARKED_ROW;
const COLOR_FIELD: Color = Color::Rgb(0x14, 0x18, 0x22);
/// Rows the choices may wrap onto before the rest are left out.
const CHOICE_ROWS_MAX: usize = 4;
/// A prompt chip shows at most this much of the prompt until it is edited.
const PROMPT_CHIP_WIDTH_MAX: usize = 40;
/// A field is at least this wide, so a blank one still reads as a place to type.
const FIELD_WIDTH_MIN: usize = 12;
const LIST_WIDTH_PERCENT: u32 = 58;
/// Narrower lists leave out the priority and effort columns.
const TIERS_LIST_WIDTH_MIN: u16 = 56;
const TIER_WIDTH: usize = 7;
const ID_WIDTH: usize = 9;
/// The mark bar, the running dot, and a space precede the identifier.
const ID_COLUMN: u16 = 3;
const BAND_WARNING_ROWS: u16 = 2;
/// The band lists the session's tasks on at most one row per this many terminal rows.
const TASK_ROWS_HEIGHT_DIVISOR: u16 = 5;
/// Shorter terminals keep one warning row and drop the row under the band.
const ROOMY_HEIGHT_MIN: u16 = 20;

pub(crate) fn render(frame: &mut Frame, picker: &mut Picker) {
    picker.mouse_targets.clear();
    let area = frame.area();
    if area.height < 4 || area.width < 20 {
        return;
    }
    let roomy = area.height >= ROOMY_HEIGHT_MIN;
    let warning_rows = if roomy { BAND_WARNING_ROWS } else { 1 };
    let choice_rows = choice_rows(picker, usize::from(area.width.saturating_sub(2)));
    let task_rows = task_rows(picker, area.height);
    let band_height =
        1 + u16::try_from(task_rows.len() + choice_rows.len()).unwrap_or(0) + warning_rows;
    let band = Rect::new(area.x, area.y + 1, area.width, band_height);
    let body_top = band.bottom() + u16::from(roomy);
    let footer = Rect::new(area.x, area.bottom() - 1, area.width, 1);
    let body = Rect::new(
        area.x,
        body_top,
        area.width,
        footer.y.saturating_sub(body_top),
    );
    let (list, preview) = if area.width > COMPACT_WIDTH_MAX {
        let list_width =
            u16::try_from(u32::from(area.width) * LIST_WIDTH_PERCENT / 100).unwrap_or(area.width);
        (
            Rect::new(body.x, body.y, list_width, body.height),
            Some(Rect::new(
                body.x + list_width + 1,
                body.y,
                body.width.saturating_sub(list_width + 1),
                body.height,
            )),
        )
    } else {
        (body, None)
    };
    let tiers = list.width >= TIERS_LIST_WIDTH_MIN;
    render_header(
        frame,
        Rect::new(area.x, area.y, area.width, 1),
        picker,
        list,
        tiers,
    );
    render_band(frame, band, picker, &task_rows, &choice_rows);
    let highlighted_row = render_list(frame, list, picker, tiers);
    if let Some(preview) = preview {
        for row in list.y..list.bottom() {
            let (symbol, color) = if Some(row) == highlighted_row {
                ("▶", COLOR_ACCENT)
            } else {
                ("│", COLOR_RULE)
            };
            frame
                .buffer_mut()
                .set_string(list.right(), row, symbol, Style::new().fg(color));
        }
        render_preview(frame, preview, picker);
    }
    render_footer(frame, footer, picker);
}

fn render_header(frame: &mut Frame, area: Rect, picker: &Picker, list: Rect, tiers: bool) {
    let (scope, status) = match &picker.listing {
        Listing::Loading => (String::new(), "loading open tasks…".to_string()),
        Listing::Failed(_) => (String::new(), String::new()),
        Listing::Loaded { scope, hidden } => {
            let scope = match scope {
                ProjectScope::Project(id) => id.to_string(),
                ProjectScope::Projects(scope) => format!("default scope {scope}"),
                ProjectScope::All | ProjectScope::Directory(_) => "all projects".into(),
            };
            let total = picker.task_count();
            let shown = picker.matches().len();
            let mut status = if picker.query().is_empty() {
                format!("{total} open tasks")
            } else {
                format!("{shown} of {total} open tasks")
            };
            if *hidden > 0 {
                let _ = write!(status, ", {hidden} more not listed");
            }
            (scope, status)
        }
    };
    let status_width = u16::try_from(status.width())
        .unwrap_or(u16::MAX)
        .min(area.width);
    frame.buffer_mut().set_string(
        area.right() - status_width,
        area.y,
        &status,
        Style::new().fg(COLOR_MUTED),
    );
    let mut spans = Vec::new();
    if !scope.is_empty() {
        spans.extend([Span::raw(clean(&scope)).bold(), Span::raw("  ")]);
    }
    spans.extend([
        "pwf session".fg(COLOR_MUTED),
        Span::raw("  "),
        "/ ".fg(COLOR_ACCENT).bold(),
    ]);
    let search_x = area.x + u16::try_from(Line::from(spans.clone()).width()).unwrap_or(u16::MAX);
    let query = picker.query();
    if query.is_empty() {
        spans.push("type to search".fg(COLOR_MUTED));
    } else {
        spans.push(Span::raw(clean(query)));
    }
    let left = Line::from(spans);
    let left_width = u16::try_from(left.width()).unwrap_or(u16::MAX);
    let room = area.width.saturating_sub(status_width + 2);
    frame.buffer_mut().set_line(area.x, area.y, &left, room);
    let cursor_x =
        search_x + u16::try_from(clean(picker.query_before_cursor()).width()).unwrap_or(u16::MAX);
    if cursor_x < area.x + room {
        frame.set_cursor_position(Position::new(cursor_x, area.y));
    }
    let labels_x = list
        .right()
        .saturating_sub(u16::try_from(2 * TIER_WIDTH + 1).unwrap_or(0));
    if tiers
        && left_width + 1 < labels_x.saturating_sub(area.x)
        && labels_x + 15 <= area.right() - status_width
    {
        let labels = format!("{:>TIER_WIDTH$} {:>TIER_WIDTH$}", "priority", "effort");
        frame
            .buffer_mut()
            .set_string(labels_x, area.y, labels, Style::new().fg(COLOR_MUTED));
    }
}

/// The command Enter runs with the room left for marks, its tasks with their titles, the
/// choices, then the plan's warnings.
fn render_band(
    frame: &mut Frame,
    area: Rect,
    picker: &mut Picker,
    task_rows: &[Line<'static>],
    choice_rows: &[Vec<Chip>],
) {
    frame
        .buffer_mut()
        .set_style(area, Style::new().bg(COLOR_BAND));
    let inner = Rect::new(
        area.x + 1,
        area.y,
        area.width.saturating_sub(2),
        area.height,
    );
    let marked = picker.marks().map_or(0, |marks| marks.iter().len());
    let slots = Line::from(vec![
        "●".repeat(marked).fg(COLOR_ACCENT),
        "○"
            .repeat(SESSION_TASKS_MAX.saturating_sub(marked))
            .fg(COLOR_MUTED),
    ]);
    let slots_width = u16::try_from(slots.width()).unwrap_or(u16::MAX);
    let command_width = inner.width.saturating_sub(slots_width + 2);
    let command = match (&picker.listing, picker.command_line()) {
        (Listing::Failed(error), _) => Line::from(vec![
            "⚠ ".fg(COLOR_ALERT).bold(),
            Span::raw(format!("Cannot list the open tasks: {}", clean(error))),
        ]),
        (_, Some(command)) => Line::from(vec![
            "$ ".fg(COLOR_MUTED),
            Span::raw(clean(&command)).fg(COLOR_EMPHASIS).bold(),
        ]),
        (Listing::Loading, None) => Line::from("$ pwf session".fg(COLOR_MUTED)),
        (Listing::Loaded { .. }, None) => Line::from("No open task to start.".fg(COLOR_MUTED)),
    };
    set_cut_line(frame, inner.x, inner.y, &command, command_width);
    if inner.width > slots_width {
        frame
            .buffer_mut()
            .set_line(inner.right() - slots_width, inner.y, &slots, slots_width);
    }
    let mut y = inner.y + 1;
    for row in task_rows {
        set_cut_line(frame, inner.x, y, row, inner.width);
        y += 1;
    }
    for row in choice_rows {
        render_chips(frame, inner.x, y, inner.width, picker, row);
        y += 1;
    }
    let rows = usize::from(area.bottom().saturating_sub(y));
    for (offset, line) in band_warnings(picker, rows).iter().enumerate() {
        let y = y + u16::try_from(offset).unwrap_or(u16::MAX);
        set_cut_line(frame, inner.x, y, line, inner.width);
    }
}

/// The tasks Enter starts, each ID with its title, on at most a fifth of the terminal's `height`
/// and one row; when they do not fit, the last row says how many more there are.
fn task_rows(picker: &Picker, height: u16) -> Vec<Line<'static>> {
    let records = picker.selection_records();
    let rows_max = usize::from(height / TASK_ROWS_HEIGHT_DIVISOR).max(1);
    let shown = if records.len() > rows_max {
        rows_max - 1
    } else {
        records.len()
    };
    let mut rows = records[..shown]
        .iter()
        .map(|record| {
            Line::from(vec![
                format!("{:<ID_WIDTH$} ", record.id.as_str()).fg(record_color(record)),
                Span::raw(clean(&record.title)),
            ])
        })
        .collect::<Vec<_>>();
    if shown < records.len() {
        rows.push(Line::from(
            format!("+{} more tasks", records.len() - shown).fg(COLOR_MUTED),
        ));
    }
    rows
}

/// One choice in the band: what it shows, the choice a click changes, and, for the field taking
/// the keys, where its cursor sits.
struct Chip {
    line: Line<'static>,
    target: ChoiceTarget,
    /// Columns from the chip's start to the field's cursor.
    cursor: Option<usize>,
    /// Snippet chips sit closer together.
    snippet: bool,
}

impl Chip {
    fn width(&self) -> usize {
        self.line.width()
    }
}

/// The choices as chips, wrapped onto at most `CHOICE_ROWS_MAX` rows of `width` columns.
fn choice_rows(picker: &Picker, width: usize) -> Vec<Vec<Chip>> {
    let mut rows: Vec<Vec<Chip>> = Vec::new();
    let mut used = 0;
    for chip in choice_chips(picker, width) {
        let gap = match rows.last().and_then(|row| row.last()) {
            Some(previous) if previous.snippet && chip.snippet => 1,
            Some(_) => 2,
            None => 0,
        };
        if rows.is_empty() || (used > 0 && used + gap + chip.width() > width) {
            if rows.len() == CHOICE_ROWS_MAX {
                break;
            }
            used = chip.width();
            rows.push(vec![chip]);
        } else {
            used += gap + chip.width();
            if let Some(row) = rows.last_mut() {
                row.push(chip);
            }
        }
    }
    rows
}

fn choice_chips(picker: &Picker, width: usize) -> Vec<Chip> {
    let choices = &picker.choices;
    let current = choices.current();
    let resolved = choices.resolved();
    let agent = AgentSelection {
        agent: resolved.agent,
        account: resolved.account,
    }
    .to_string();
    let model = resolved
        .model
        .map_or_else(|| "agent config".to_string(), |model| model.to_string());
    let mut chips = vec![
        value_chip(
            "agent",
            &agent,
            current.agent.is_some(),
            ChoiceTarget::Agent,
        ),
        match choices.focus() {
            Some(TypedChoice::Model) => field_chip(picker, TypedChoice::Model, width),
            _ => value_chip(
                "model",
                &model,
                current.model.is_some(),
                ChoiceTarget::Model,
            ),
        },
        value_chip(
            "effort",
            resolved.effort.as_str(),
            current.effort.is_some(),
            ChoiceTarget::Effort,
        ),
    ];
    for (position, snippet) in choices.options().snippets().enumerate() {
        chips.push(snippet_chip(snippet, choices.is_on(snippet), position));
    }
    chips.push(match choices.focus() {
        Some(TypedChoice::Prompt) => field_chip(picker, TypedChoice::Prompt, width),
        _ => prompt_chip(current.pushed_prompt.as_ref().map(AsRef::as_ref)),
    });
    chips
}

/// `agent claude:alt`, warm when chosen, or faint and marked `(default)` when the settings
/// choose it.
fn value_chip(label: &str, value: &str, chosen: bool, target: ChoiceTarget) -> Chip {
    let background = if chosen {
        COLOR_CHOSEN_CHIP
    } else {
        COLOR_CHIP
    };
    let mut spans = vec![
        format!(" {label} ").fg(COLOR_MUTED),
        if chosen {
            clean(value).fg(COLOR_EMPHASIS).bold()
        } else {
            clean(value).fg(COLOR_MUTED)
        },
    ];
    if !chosen {
        spans.push(" (default)".fg(COLOR_MUTED).italic());
    }
    spans.push(Span::raw(" "));
    Chip {
        line: Line::from(spans).bg(background),
        target,
        cursor: None,
        snippet: false,
    }
}

fn snippet_chip(snippet: SessionSnippetOption<'_>, on: bool, position: usize) -> Chip {
    let text = format!(" {} ", clean(snippet.id()));
    let style = if on {
        Style::new().fg(COLOR_ACCENT_TEXT).bg(COLOR_ACCENT).bold()
    } else {
        Style::new().fg(COLOR_MUTED).bg(COLOR_CHIP)
    };
    Chip {
        line: Line::from(Span::styled(text, style)),
        target: ChoiceTarget::Snippet(position),
        cursor: None,
        snippet: true,
    }
}

fn prompt_chip(prompt: Option<&str>) -> Chip {
    let (text, background) = match prompt {
        Some(prompt) => (
            truncate_to_width(&clean(prompt), PROMPT_CHIP_WIDTH_MAX).fg(COLOR_EMPHASIS),
            COLOR_CHOSEN_CHIP,
        ),
        None => ("none".fg(COLOR_MUTED), COLOR_CHIP),
    };
    Chip {
        line: Line::from(vec![" prompt ".fg(COLOR_MUTED), text, Span::raw(" ")]).bg(background),
        target: ChoiceTarget::Prompt,
        cursor: None,
        snippet: false,
    }
}

/// The label, then the field's text on a dark ground, scrolled so its cursor stays in the row's
/// `width`.
fn field_chip(picker: &Picker, choice: TypedChoice, width: usize) -> Chip {
    let (label, target) = match choice {
        TypedChoice::Model => ("model", ChoiceTarget::Model),
        TypedChoice::Prompt => ("prompt", ChoiceTarget::Prompt),
    };
    let label = format!(" {label} ");
    let room = width.saturating_sub(label.width() + 1).max(1);
    let before = clean(picker.choices.text_before_cursor(choice));
    let text = clean(picker.choices.text(choice));
    let after = text.get(before.len()..).unwrap_or_default();
    let mut shown_before = before.as_str();
    while shown_before.width() + 1 > room {
        let mut characters = shown_before.chars();
        characters.next();
        shown_before = characters.as_str();
    }
    let shown = truncate_to_width(&format!("{shown_before}{after}"), room);
    let padding = FIELD_WIDTH_MIN.min(room).saturating_sub(shown.width());
    let field = Style::new().fg(COLOR_EMPHASIS).bg(COLOR_FIELD);
    Chip {
        line: Line::from(vec![
            label.clone().fg(COLOR_ACCENT).bold().bg(COLOR_CHOSEN_CHIP),
            Span::styled(shown, field),
            Span::styled(" ".repeat(padding), field),
        ]),
        target,
        cursor: Some(label.width() + shown_before.width()),
        snippet: false,
    }
}

/// Draws one row of chips from `x`, registering each as a click target and placing the
/// terminal cursor in a field.
fn render_chips(frame: &mut Frame, x: u16, y: u16, width: u16, picker: &mut Picker, row: &[Chip]) {
    let right = x + width;
    let mut chip_x = x;
    let mut previous_snippet = None;
    for chip in row {
        if let Some(previous_snippet) = previous_snippet {
            chip_x += if previous_snippet && chip.snippet {
                1
            } else {
                2
            };
        }
        previous_snippet = Some(chip.snippet);
        if chip_x >= right {
            break;
        }
        let room = right - chip_x;
        set_cut_line(frame, chip_x, y, &chip.line, room);
        let chip_width = u16::try_from(chip.width()).unwrap_or(u16::MAX).min(room);
        picker.mouse_targets.push((
            Rect::new(chip_x, y, chip_width, 1),
            MouseTarget::Choice(chip.target),
        ));
        if let Some(cursor) = chip.cursor {
            let cursor_x = chip_x + u16::try_from(cursor).unwrap_or(u16::MAX);
            if cursor_x < right {
                frame.set_cursor_position(Position::new(cursor_x, y));
            }
        }
        chip_x += chip_width;
    }
}

/// At most `rows` lines; the last one says how many more warnings the band leaves out.
fn band_warnings(picker: &Picker, rows: usize) -> Vec<Line<'static>> {
    let Some(plan) = &picker.plan else {
        return Vec::new();
    };
    let warnings = match &plan.outcome {
        PlanOutcome::Pending => {
            return vec![Line::from(
                format!("checking {}…", plan.task_ids.identity()).fg(COLOR_MUTED),
            )];
        }
        PlanOutcome::Failed(error) => {
            return vec![Line::from(vec![
                "⚠ ".fg(COLOR_ALERT).bold(),
                Span::raw(format!("pwf cannot plan this session: {}", clean(error))),
            ])];
        }
        PlanOutcome::Ready(warnings) if warnings.is_empty() => {
            return vec![Line::from("no blocker or claim warnings".fg(COLOR_MUTED))];
        }
        PlanOutcome::Ready(warnings) => warnings,
    };
    let mut lines = warnings
        .iter()
        .map(|warning| warning_line(picker, warning))
        .collect::<Vec<_>>();
    if lines.len() > rows && rows > 0 {
        let left_out = lines.len() - rows + 1;
        lines.truncate(rows);
        if let Some(last) = lines.last_mut() {
            last.spans
                .push(format!("  +{left_out} more").fg(COLOR_MUTED));
        }
    }
    lines
}

fn warning_line(picker: &Picker, warning: &PlanWarning) -> Line<'static> {
    let mark = "⚠ ".fg(COLOR_ALERT).bold();
    match warning {
        PlanWarning::Blocker { id, state, title } => {
            let blocked = picker
                .blocked_selection(id)
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>();
            let title = title
                .as_deref()
                .map_or_default(|title| format!(": {}", clean(title)));
            let mut spans = vec![mark];
            if blocked.is_empty() {
                spans.push(Span::raw("blocked by "));
            } else {
                spans.push(blocked.join(", ").fg(COLOR_ALERT));
                spans.push(Span::raw(if blocked.len() == 1 {
                    " is blocked by "
                } else {
                    " are blocked by "
                }));
            }
            spans.push(clean(id).fg(COLOR_ALERT));
            spans.push(Span::raw(format!(" ({}){title}", clean(state))));
            Line::from(spans)
        }
        PlanWarning::MalformedBlockers { path, reason } => Line::from(vec![
            mark,
            Span::raw(format!(
                "malformed blocked_by in {}: {}",
                clean(path),
                clean(reason)
            )),
        ]),
        PlanWarning::Claimed { task_id, claimant } => Line::from(vec![
            mark,
            clean(task_id).fg(COLOR_ALERT),
            Span::raw(format!(
                " is running under {}; the new agent takes it over",
                clean(claimant)
            )),
        ]),
    }
}

/// Draws the matching tasks around the highlight; returns the highlighted row's position.
fn render_list(frame: &mut Frame, area: Rect, picker: &mut Picker, tiers: bool) -> Option<u16> {
    let message = match &picker.listing {
        Listing::Loading => Some("Loading open tasks…".to_string()),
        Listing::Failed(error) => Some(format!("Cannot list the open tasks: {}", clean(error))),
        Listing::Loaded { .. } if picker.task_count() == 0 => {
            Some("No open tasks here.".to_string())
        }
        Listing::Loaded { .. } if picker.matches().len() == 0 => {
            Some(format!("No open task matches “{}”.", clean(picker.query())))
        }
        Listing::Loaded { .. } => None,
    };
    if let Some(message) = message {
        let line = Line::from(message.fg(COLOR_MUTED));
        set_cut_line(
            frame,
            area.x + ID_COLUMN,
            area.y,
            &line,
            area.width.saturating_sub(ID_COLUMN),
        );
        return None;
    }
    let height = usize::from(area.height);
    let highlight = picker.highlight();
    if highlight < picker.list_scroll {
        picker.list_scroll = highlight;
    } else if highlight >= picker.list_scroll + height {
        picker.list_scroll = highlight + 1 - height;
    }
    let scroll = picker.list_scroll;
    let mut highlighted_row = None;
    let mut targets = Vec::new();
    for (offset, (position, record)) in picker
        .matches()
        .enumerate()
        .skip(scroll)
        .take(height)
        .enumerate()
    {
        let y = area.y + u16::try_from(offset).unwrap_or(u16::MAX);
        let row = Rect::new(area.x, y, area.width, 1);
        let highlighted = position == highlight;
        if highlighted {
            highlighted_row = Some(y);
        }
        render_row(frame, row, picker, record, highlighted, tiers);
        targets.push((row, MouseTarget::Row(position)));
    }
    picker.mouse_targets.extend(targets);
    highlighted_row
}

fn render_row(
    frame: &mut Frame,
    area: Rect,
    picker: &Picker,
    record: &Record,
    highlighted: bool,
    tiers: bool,
) {
    let marked = picker.is_marked(record);
    let buffer = frame.buffer_mut();
    if highlighted {
        buffer.set_style(area, Style::new().bg(COLOR_ACCENT));
    } else if marked {
        buffer.set_style(area, Style::new().bg(COLOR_MARKED_ROW));
    }
    let ink = |color: Color| {
        if highlighted {
            Style::new().fg(COLOR_ACCENT_TEXT).bold()
        } else {
            Style::new().fg(color)
        }
    };
    if marked {
        buffer.set_string(area.x, area.y, "▌", ink(COLOR_ACCENT));
    }
    if record.running.is_some() {
        buffer.set_string(area.x + 1, area.y, "●", ink(record_color(record)));
    }
    let blocked = |style: Style| {
        if record.blocked && !highlighted {
            style.dim().italic()
        } else {
            style
        }
    };
    let id = format!("{:<ID_WIDTH$}", record.id.as_str());
    let id_x = area.x + ID_COLUMN;
    buffer.set_stringn(
        id_x,
        area.y,
        &id,
        usize::from(area.right().saturating_sub(id_x)),
        blocked(ink(record_color(record))),
    );
    // Both tiers, the space between them, a gap before them, and the edge's margin.
    let tiers_width = if tiers { 2 * TIER_WIDTH + 3 } else { 0 };
    let title_x = id_x + u16::try_from(ID_WIDTH + 1).unwrap_or(u16::MAX);
    let title_width = usize::from(area.right().saturating_sub(title_x)).saturating_sub(tiers_width);
    let title = truncate_to_width(&clean(&record.title), title_width);
    let matched = picker.title_matches(&title);
    let title_style = blocked(if highlighted {
        ink(COLOR_ACCENT_TEXT)
    } else {
        Style::new()
    });
    let mut x = title_x;
    for (offset, character) in title.char_indices() {
        let mut style = title_style;
        if matched.iter().any(|range| range.contains(&offset)) {
            style = style.underlined();
            if !highlighted {
                style = style.fg(COLOR_EMPHASIS);
            }
        }
        buffer.set_string(x, area.y, character.to_string(), style);
        x += u16::try_from(character.to_string().width()).unwrap_or(1);
    }
    if tiers {
        let tier = |tier: Option<&str>| format!("{:>TIER_WIDTH$}", tier.unwrap_or(""));
        let tiers = format!(
            "{} {}",
            tier(record.priority.as_ref().map(AsRef::as_ref)),
            tier(record.effort.as_ref().map(AsRef::as_ref))
        );
        let tiers_x = area
            .right()
            .saturating_sub(u16::try_from(tiers.width() + 1).unwrap_or(0));
        buffer.set_string(tiers_x, area.y, tiers, ink(COLOR_MUTED));
    }
}

fn render_preview(frame: &mut Frame, area: Rect, picker: &Picker) {
    let area = inset(area);
    let Some(record) = picker.highlighted() else {
        return;
    };
    let heading = PreviewHeading::new(record, area.width, picker.home_directory.as_deref());
    let heading_rows = heading
        .lines
        .len()
        .min((usize::from(area.height) / 2).max(1));
    for (line, row) in heading.lines.iter().take(heading_rows).zip(area.rows()) {
        frame.buffer_mut().set_line(row.x, row.y, line, row.width);
    }
    let body_top = area
        .y
        .saturating_add(u16::try_from(heading_rows + 1).unwrap_or(u16::MAX));
    if body_top >= area.bottom() {
        return;
    }
    let body = Rect::new(area.x, body_top, area.width, area.bottom() - body_top);
    let mut layout = BodyLayout::new(body.width);
    layout.extend_to_rows(record.body(), usize::from(body.height));
    for (line, row) in layout.lines().iter().zip(body.rows()) {
        frame.buffer_mut().set_line(row.x, row.y, line, row.width);
    }
}

fn render_footer(frame: &mut Frame, area: Rect, picker: &mut Picker) {
    let hints: &[(&str, &str, Option<KeyCode>)] = if picker.choices.focus().is_some() {
        &[
            ("⏎", "done", Some(KeyCode::Enter)),
            ("↑↓", "earlier values", None),
            ("esc", "back to search", Some(KeyCode::Esc)),
        ]
    } else {
        &[
            ("⏎", "dispatch", Some(KeyCode::Enter)),
            ("tab", "mark", Some(KeyCode::Tab)),
            ("alt+a m e p 1-9", "choose", None),
            ("esc", "leave", Some(KeyCode::Esc)),
        ]
    };
    let notice_width = picker
        .notice
        .as_ref()
        .map_or(0, |notice| notice.text.width() + 2);
    let labeled_width = hints
        .iter()
        .map(|(key, label, _)| key.width() + 1 + label.width())
        .sum::<usize>()
        + 3 * (hints.len() - 1);
    let labeled = labeled_width + notice_width <= usize::from(area.width);
    let mut spans = Vec::new();
    let mut targets = Vec::new();
    let mut used = 0_usize;
    for &(key, label, code) in hints {
        if !spans.is_empty() {
            let gap = if labeled { "   " } else { "  " };
            spans.push(Span::raw(gap));
            used += gap.len();
        }
        let start = used;
        spans.push(key.bold());
        used += key.width();
        if labeled {
            let label = format!(" {label}");
            used += label.width();
            spans.push(label.fg(COLOR_MUTED));
        }
        if let Some(code) = code {
            targets.push((start, used - start, code));
        }
    }
    let hints = Line::from(spans);
    let hints_width = u16::try_from(hints.width())
        .unwrap_or(u16::MAX)
        .min(area.width);
    let hints_x = area.right() - hints_width;
    frame
        .buffer_mut()
        .set_line(hints_x, area.y, &hints, hints_width);
    for (start, width, code) in targets {
        let x = hints_x + u16::try_from(start).unwrap_or(u16::MAX);
        let target =
            Rect::new(x, area.y, u16::try_from(width).unwrap_or(u16::MAX), 1).intersection(area);
        picker.mouse_targets.push((target, MouseTarget::Key(code)));
    }
    if let Some(notice) = &picker.notice {
        let color = if notice.alert {
            COLOR_ALERT
        } else {
            COLOR_MUTED
        };
        let line = Line::from(clean(&notice.text).fg(color));
        set_cut_line(
            frame,
            area.x,
            area.y,
            &line,
            hints_x.saturating_sub(area.x + 2),
        );
    }
}

/// Draws `line` in at most `width` columns, ending in `…` when it is cut.
fn set_cut_line(frame: &mut Frame, x: u16, y: u16, line: &Line<'_>, width: u16) {
    if width == 0 {
        return;
    }
    let buffer = frame.buffer_mut();
    if line.width() <= usize::from(width) {
        buffer.set_line(x, y, line, width);
        return;
    }
    buffer.set_line(x, y, line, width - 1);
    let style = line.spans.last().map_or_else(Style::new, |span| span.style);
    buffer.set_string(x + width - 1, y, "…", style);
}
