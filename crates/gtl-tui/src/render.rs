use gtl_models::tui_keybindings::TuiKeybindingAction;
use ratatui::{
    Frame,
    layout::Alignment,
    text::{Line, Span, Text},
    widgets::{Block, BorderType, Paragraph, Scrollbar, ScrollbarState},
};
use unicode_width::UnicodeWidthStr as _;

use super::{
    browser::{self, Ellipsis},
    chrome, code, dialog,
    document::printable,
    pager::{Mode, Pager, ShownFile},
    theme::ThemeStyles,
};

const BADGE: &str = " gtl ";
const SCREEN_NAME: &str = " DIFF ";

pub(super) fn draw(frame: &mut Frame<'_>, pager: &Pager, loading: bool) {
    let area = frame.area();
    frame.render_widget(Block::new().style(pager.theme.background), area);
    if pager.screen().is_too_small() {
        chrome::draw_too_small(frame, pager.keybindings());
        return;
    }
    header(frame, pager, loading);
    match pager.mode {
        Mode::Help { offset } => chrome::draw_help(
            frame,
            &pager.theme,
            pager.screen().page.body,
            pager.help(),
            offset,
        ),
        _ => diff(frame, pager, loading),
    }
    status(frame, pager, loading);
    chrome::draw_buttons(
        frame,
        &pager.theme,
        &pager.screen().page.buttons,
        pager.hover,
        |action| match action {
            TuiKeybindingAction::Search => matches!(pager.mode, Mode::Search(_)),
            TuiKeybindingAction::Help => matches!(pager.mode, Mode::Help { .. }),
            _ => false,
        },
    );
    if let Mode::Push(dialog) = &pager.mode {
        dialog::draw(frame, &pager.theme, pager.hover, dialog);
    }
}

/// Names the one file shown with its status and line counts, or else the comparison.
fn header(frame: &mut Frame<'_>, pager: &Pager, loading: bool) {
    let theme = &pager.theme;
    let area = pager.screen().page.header;
    let loading = if loading { "  ◌ loading" } else { "" };
    let pushed = pager.pushed_label().unwrap_or_default();
    let mut spans = vec![
        Span::styled(BADGE, theme.badge),
        Span::styled(SCREEN_NAME, theme.text_bold),
        Span::raw(" "),
    ];
    let used = BADGE.width() + SCREEN_NAME.width() + 1 + pushed.width() + loading.width();
    let available = usize::from(area.width).saturating_sub(used);
    if let Some(shown) = pager.shown_file() {
        spans.extend(file_spans(pager, shown, available, theme));
    } else {
        let title = if pager.document().title().is_empty() {
            "Terminal diff"
        } else {
            pager.document().title()
        };
        spans.push(Span::styled(
            browser::fit(title, available, Ellipsis::Leading),
            theme.muted,
        ));
    }
    spans.push(Span::styled(pushed, theme.added));
    spans.push(Span::styled(loading, theme.muted));
    frame.render_widget(Paragraph::new(Line::from(spans)).style(theme.surface), area);
}

fn file_spans(
    pager: &Pager,
    shown: ShownFile,
    available: usize,
    theme: &ThemeStyles,
) -> Vec<Span<'static>> {
    let file = pager.document().file(shown.file);
    let (status, status_style) = theme.file_status(file.status);
    let added = format!(" +{}", file.added);
    let removed = format!(" −{}", file.removed);
    let path_width = available.saturating_sub(status.width() + added.width() + removed.width());
    vec![
        Span::styled(status, status_style),
        Span::styled(
            browser::fit(&file.path, path_width, Ellipsis::Leading),
            theme.text_bold,
        ),
        Span::styled(added, theme.added),
        Span::styled(removed, theme.removed),
    ]
}

fn diff(frame: &mut Frame<'_>, pager: &Pager, loading: bool) {
    let pane = pager.screen().page.body;
    let title = match pager.shown_file() {
        Some(shown) => format!(
            "File {}/{} · {}",
            shown.file.get() + 1,
            shown.count,
            pager.document().title()
        ),
        None => pager.current_file().map_or_else(
            || "Changes".to_owned(),
            |file| pager.document().file(file).path.clone(),
        ),
    };
    let ellipsis = if pager.shown_file().is_some() {
        Ellipsis::Trailing
    } else {
        Ellipsis::Leading
    };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(pager.theme.border)
        .title(Line::styled(
            format!(
                " {} ",
                browser::fit(&title, usize::from(pane.width).saturating_sub(6), ellipsis)
            ),
            pager.theme.text_bold,
        ));
    frame.render_widget(block, pane);
    if pager.document().file_count() == 0 {
        let message = if loading {
            "\nReading your comparison…"
        } else {
            "\n✓  No file changes\n\nThis comparison is clean."
        };
        frame.render_widget(
            Paragraph::new(message)
                .alignment(Alignment::Center)
                .style(pager.theme.muted),
            pager.screen().content,
        );
    } else {
        code::draw(frame, pager, pager.screen().content);
    }
    let Some(scroll_area) = pager.diff_scrollbar() else {
        return;
    };
    let position = pager.layout().progress(pager.offset());
    let end = pager.layout().progress(pager.offset() + pager.page_rows());
    let mut state = ScrollbarState::new(pager.layout().progress_total())
        .position(position)
        .viewport_content_length(end - position);
    frame.render_stateful_widget(
        Scrollbar::default()
            .begin_symbol(Some("▴"))
            .end_symbol(Some("▾"))
            .thumb_style(pager.theme.scrollbar)
            .track_style(pager.theme.border),
        scroll_area,
        &mut state,
    );
}

fn status(frame: &mut Frame<'_>, pager: &Pager, loading: bool) {
    let area = pager.screen().page.status;
    if pager.push_progress.is_running() && !matches!(pager.mode, Mode::Search(_)) {
        pager.push_progress.draw(frame, area, &pager.theme);
        return;
    }
    let text = match &pager.mode {
        Mode::Search(query) => Text::from(Line::from(vec![
            Span::styled(" / ", pager.theme.accent_bold),
            Span::raw(format!("{}▏", printable(query.as_str()))),
        ])),
        _ if loading => Text::from(Line::styled(
            format!(" {}", pager.loading_label()),
            pager.theme.accent,
        )),
        _ if !pager.status.is_empty() => chrome::message_text(&pager.theme, &pager.status, area),
        _ => Text::from(summary(pager)),
    };
    frame.render_widget(Paragraph::new(text), area);
}

/// The shown files' size, the context density, and how far the view has read.
fn summary(pager: &Pager) -> Line<'static> {
    let document = pager.document();
    let (files, added, removed) = match pager.shown_file() {
        Some(shown) => {
            let file = document.file(shown.file);
            (
                format!(" file {}/{} ", shown.file.get() + 1, shown.count),
                file.added,
                file.removed,
            )
        }
        None => (
            format!(" {} files ", document.file_count()),
            document.added(),
            document.removed(),
        ),
    };
    let progress = pager.layout().progress(pager.offset() + pager.page_rows()) * 100
        / pager.layout().progress_total().max(1);
    Line::from(vec![
        Span::styled(files, pager.theme.muted),
        Span::styled(format!("+{added} "), pager.theme.added),
        Span::styled(format!("−{removed}"), pager.theme.removed),
        Span::styled(
            format!(
                " · {} · {progress}%",
                if pager.full() { "full" } else { "hunks" }
            ),
            pager.theme.muted,
        ),
    ])
}
