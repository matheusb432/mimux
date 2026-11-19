use gtl_models::{
    diffs::CommitIdAbbreviation,
    tui_keybindings::{TuiKeybindingAction, TuiKeybindings},
};
use gtl_wire::{terminal_diff::overview::TerminalLineChanges, viewer::ViewerCommitSummary};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span, Text},
    widgets::{Block, ListItem},
};
use unicode_width::UnicodeWidthStr as _;

use super::{
    FileEntry, Mode, Overview, PanelLayout, WrappedLines,
    history::OverviewHistory,
    pending::{ListingExtent, ListingState, PendingProjects},
    rows::{self, OverviewRow, RowFiles},
    section::{FileList, Section, SectionContent, SectionSource, SectionState},
};
use crate::{
    browser::{self, BrowserChrome, BrowserGeometry, BrowserTargets, Ellipsis},
    chrome::{self, Page},
    dialog,
    push::{self, PushProgress},
    screen::{Control, Panel, Target},
    status,
    theme::ThemeStyles,
    wrap::wrap_lines,
};

const CONTROLS: [Control; 8] = [
    Control::new(TuiKeybindingAction::Select, "Diff"),
    Control::new(TuiKeybindingAction::ShowDiff, "All diffs"),
    Control::pair(
        TuiKeybindingAction::PreviousProject,
        TuiKeybindingAction::NextProject,
        "Project",
    ),
    Control::new(TuiKeybindingAction::Push, "Push"),
    Control::new(TuiKeybindingAction::Refresh, "Refresh"),
    Control::new(TuiKeybindingAction::OpenProjects, "Projects"),
    Control::new(TuiKeybindingAction::Help, "Help"),
    Control::EXIT,
];
const SIDE_BY_SIDE_WIDTH_MIN: u16 = 100;
const SIDE_BY_SIDE_HEIGHT_MIN: u16 = 12;
/// Body rows that fit both panels stacked, each with its border, filter, and two rows.
const STACKED_BODY_HEIGHT_MIN: u16 = 12;
const COMMITS_SHARE_PERCENT: u16 = 60;
const SEPARATOR: &str = " · ";

const COMMITS_TARGETS: BrowserTargets<usize> = BrowserTargets {
    filter: Target::Filter(Panel::Commits),
    item: |item| Target::Item(Panel::Commits, item),
    scrollbar: Target::ListScrollbar(Panel::Commits),
};
const FILES_TARGETS: BrowserTargets<usize> = BrowserTargets {
    filter: Target::Filter(Panel::Files),
    item: |item| Target::Item(Panel::Files, item),
    scrollbar: Target::ListScrollbar(Panel::Files),
};

impl Overview {
    /// Derives this frame's regions, wrapped rows, scroll positions, and mouse targets.
    pub fn prepare_frame(&mut self, area: Rect, keybindings: &TuiKeybindings, theme: &ThemeStyles) {
        self.settle();
        let status_height = if self.push_progress.is_running() {
            PushProgress::height(area.height)
        } else {
            status::height(&self.status, area.width, area.height)
        };
        let page = Page::new(area, keybindings, &CONTROLS, self.exit, status_height);
        self.targets.clear();
        self.layout = place(page, self.focus, matches!(self.mode, Mode::Help { .. }));
        if self.layout.page.is_too_small() {
            return;
        }
        if let Some(geometry) = self.layout.commits {
            let width = geometry.item_width();
            if !self.row_lines.current || self.row_lines.width != width {
                self.row_lines = WrappedLines {
                    width,
                    current: true,
                    items: self.wrap_rows(usize::from(width), theme),
                };
            }
            let lines = &self.row_lines;
            self.commits
                .prepare_rows(&geometry, |item| lines.height(item));
            self.commits
                .push_targets(&geometry, &COMMITS_TARGETS, &mut self.targets);
        }
        if let Some(geometry) = self.layout.files {
            let width = geometry.item_width();
            if !self.file_lines.current || self.file_lines.width != width {
                let list = match self.row_files() {
                    RowFiles::Listed(list) => Some(list),
                    RowFiles::Loading | RowFiles::Failed(_) | RowFiles::Unavailable => None,
                };
                let items = self
                    .file_entries
                    .iter()
                    .map(|entry| file_lines(*entry, list, usize::from(width), theme))
                    .collect();
                self.file_lines = WrappedLines {
                    width,
                    current: true,
                    items,
                };
            }
            let lines = &self.file_lines;
            self.files
                .prepare_rows(&geometry, |item| lines.height(item));
            self.files
                .push_targets(&geometry, &FILES_TARGETS, &mut self.targets);
        }
        self.targets.extend(
            self.layout
                .headings
                .iter()
                .map(|&(panel, area)| (area, Target::Heading(panel))),
        );
        self.layout.page.push_control_targets(&mut self.targets);
        if let Mode::Push(dialog) = &mut self.mode {
            dialog.place(area, keybindings);
            self.targets.clear();
            dialog.push_targets(&mut self.targets);
        }
    }
}

impl Overview {
    fn wrap_rows(&self, width: usize, theme: &ThemeStyles) -> Vec<Vec<Line<'static>>> {
        self.rows
            .iter()
            .map(|row| row_lines(*row, &self.sections, self.history.as_ref(), width, theme))
            .collect()
    }
}

/// Commits about 60% right of files when wide, stacked when narrow, and only the focused panel
/// under the other's heading when short.
fn place(page: Page, focus: Panel, help: bool) -> PanelLayout {
    let body = page.body;
    let mut layout = PanelLayout {
        page,
        ..PanelLayout::default()
    };
    if help || layout.page.is_too_small() {
        return layout;
    }
    let constraints = [
        Constraint::Percentage(COMMITS_SHARE_PERCENT),
        Constraint::Fill(1),
    ];
    let (commits, files) = if body.width >= SIDE_BY_SIDE_WIDTH_MIN
        && layout.page.area.height >= SIDE_BY_SIDE_HEIGHT_MIN
    {
        let [files, commits] = Layout::horizontal([
            Constraint::Fill(1),
            Constraint::Percentage(COMMITS_SHARE_PERCENT),
        ])
        .spacing(1)
        .areas(body);
        (Some(commits), Some(files))
    } else if body.height >= STACKED_BODY_HEIGHT_MIN {
        let [commits, files] = Layout::vertical(constraints).areas(body);
        (Some(commits), Some(files))
    } else {
        let other = match focus {
            Panel::Commits => Panel::Files,
            Panel::Files => Panel::Commits,
        };
        let [heading, rest] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(body);
        layout.headings.push((other, heading));
        match focus {
            Panel::Commits => (Some(rest), None),
            Panel::Files => (None, Some(rest)),
        }
    };
    layout.commits = commits.map(BrowserGeometry::new);
    layout.files = files.map(BrowserGeometry::new);
    layout
}

pub(crate) fn draw(
    frame: &mut Frame<'_>,
    overview: &Overview,
    theme: &ThemeStyles,
    keybindings: &TuiKeybindings,
    help_text: &str,
) {
    frame.render_widget(Block::new().style(theme.background), frame.area());
    let page = &overview.layout.page;
    if page.is_too_small() {
        chrome::draw_too_small(frame, keybindings);
        return;
    }
    let (screen_name, detail) = overview.pending.as_ref().map_or_else(
        || ("OVERVIEW", summary(overview)),
        |pending| ("PENDING", pending_summary(overview, pending)),
    );
    chrome::draw_header(
        frame,
        theme,
        page.header,
        screen_name,
        (&detail, Ellipsis::Trailing),
    );
    if let Mode::Help { offset } = overview.mode {
        chrome::draw_help(frame, theme, page.body, help_text, offset);
    } else {
        if let Some(geometry) = &overview.layout.commits {
            draw_commits(frame, overview, theme, keybindings, geometry);
        }
        if let Some(geometry) = &overview.layout.files {
            draw_files(frame, overview, theme, keybindings, geometry);
        }
        for &(panel, area) in &overview.layout.headings {
            frame.render_widget(
                ratatui::widgets::Paragraph::new(heading(overview, panel, theme)),
                area,
            );
        }
    }
    if overview.push_progress.is_running() {
        overview.push_progress.draw(frame, page.status, theme);
    } else {
        chrome::draw_status(
            frame,
            theme,
            page.status,
            &overview.status,
            idle(overview, page, theme),
        );
    }
    chrome::draw_buttons(frame, theme, &page.buttons, overview.hover, |action| {
        action == TuiKeybindingAction::Help && matches!(overview.mode, Mode::Help { .. })
    });
    if let Mode::Push(dialog) = &overview.mode {
        dialog::draw(frame, theme, overview.hover, dialog);
    }
}

/// How many projects have pending work and commits, in which scope.
fn pending_summary(overview: &Overview, pending: &PendingProjects) -> String {
    let projects = overview.sections.len();
    let mut parts = vec![
        format!(
            "{projects} {}",
            if projects == 1 { "project" } else { "projects" }
        ),
        push::commits_label(commit_total(overview)),
        pending.scope_name().to_owned(),
    ];
    if let ListingState::Listed(listing) = &pending.listing
        && let ListingExtent::Cut { total } = listing.extent
    {
        parts.push(format!("listed {} of {total}", listing.projects.len()));
    }
    if pending.listing_running || matches!(pending.listing, ListingState::Listing) {
        parts.push("◌ listing".into());
    }
    parts.join(SEPARATOR)
}

/// Commits not yet pushed across the sections.
fn commit_total(overview: &Overview) -> u64 {
    overview
        .sections
        .iter()
        .filter_map(|section| {
            let content = section.content()?;
            Some(
                content
                    .commit_count
                    .saturating_sub(section.pushed_commits()),
            )
        })
        .sum()
}

/// The section's commits not yet pushed, then the pushed ones when a push left any listed.
fn commit_counts(section: &Section, content: &SectionContent) -> Vec<String> {
    let pushed = section.pushed_commits();
    let mut counts = vec![push::commits_label(
        content.commit_count.saturating_sub(pushed),
    )];
    if pushed > 0 {
        counts.push(format!("{pushed} pushed"));
    }
    counts
}

/// What the commits panel says when no section is shown.
fn empty_commits(overview: &Overview, keybindings: &TuiKeybindings) -> String {
    let Some(pending) = &overview.pending else {
        return "No matching commits".into();
    };
    match &pending.listing {
        ListingState::Listing => "Listing projects…".into(),
        ListingState::Failed(message) => message.clone(),
        ListingState::Listed(listing) => {
            let listed = listing.projects.len();
            let projects = match listing.extent {
                ListingExtent::Complete => format!(
                    "Nothing pending in {listed} {}",
                    if listed == 1 { "project" } else { "projects" }
                ),
                ListingExtent::Cut { total } => {
                    format!("Nothing pending in the first {listed} of {total} projects")
                }
            };
            match crate::help::first_key(keybindings, TuiKeybindingAction::OpenProjects) {
                Some(key) => format!("{projects}; press {key} for Projects"),
                None => projects,
            }
        }
    }
}

/// The highlighted section: its name, branch, commits, and changed lines.
fn summary(overview: &Overview) -> String {
    let Some(section) = overview.highlighted_section() else {
        return String::new();
    };
    let mut parts = vec![section.name()];
    match &section.state {
        SectionState::Loaded(content) => {
            parts.extend(content.branch.clone());
            if matches!(section.source, SectionSource::Repository(_)) {
                parts.extend(commit_counts(section, content));
            }
            let totals = content.changes.totals();
            parts.push(format!(
                "{} +{} −{}",
                files_label(totals.files.value()),
                totals.added,
                totals.removed
            ));
        }
        SectionState::Loading => {}
        SectionState::Failed(_) => parts.push("failed to load".into()),
    }
    if section.reading.is_some() {
        parts.push("◌ loading".into());
    }
    parts.join(SEPARATOR)
}

fn idle(overview: &Overview, page: &Page, theme: &ThemeStyles) -> Line<'static> {
    let Some(section) = overview.highlighted_section() else {
        return Line::default();
    };
    let text = match (section.content(), &section.source) {
        (Some(content), _) if !content.notes.is_empty() => content.notes.join(SEPARATOR),
        (_, SectionSource::Repository(request)) => {
            crate::document::printable(&request.working_directory.to_string_lossy())
        }
        (_, SectionSource::Text { .. }) => return Line::default(),
    };
    Line::styled(
        browser::fit(
            &format!(" {text}"),
            usize::from(page.status.width),
            Ellipsis::Leading,
        ),
        theme.muted,
    )
}

fn files_label(files: u64) -> String {
    format!("{files} {}", if files == 1 { "file" } else { "files" })
}

fn draw_commits(
    frame: &mut Frame<'_>,
    overview: &Overview,
    theme: &ThemeStyles,
    keybindings: &TuiKeybindings,
    geometry: &BrowserGeometry,
) {
    let listed = overview
        .rows
        .iter()
        .filter(|row| {
            matches!(
                row,
                OverviewRow::Commit { .. } | OverviewRow::History { .. }
            )
        })
        .count();
    let total = commit_total(overview);
    let title = if let Some(history) = &overview.history {
        format!(" COMMITS {} · ALL ", history.search.count())
    } else if overview.commits.filter().is_empty() {
        format!(" COMMITS {total} ")
    } else {
        format!(" COMMITS {listed}/{total} ")
    };
    let searching = overview
        .history
        .as_ref()
        .is_some_and(|history| history.search.loading());
    let empty = if searching {
        "Searching all commits…".to_owned()
    } else if overview.sections.is_empty() {
        empty_commits(overview, keybindings)
    } else {
        "No matching commits".to_owned()
    };
    let chrome = BrowserChrome {
        title,
        placeholder: "Search commits…",
        empty: &empty,
        focused: overview.focus == Panel::Commits,
        filter_focused: matches!(overview.mode, Mode::Filter(Panel::Commits)),
    };
    let rows_max = geometry.item_rows_max();
    browser::draw(
        frame,
        theme,
        keybindings,
        &overview.commits,
        geometry,
        &chrome,
        |item| cached_item(&overview.row_lines, item, rows_max),
    );
}

fn draw_files(
    frame: &mut Frame<'_>,
    overview: &Overview,
    theme: &ThemeStyles,
    keybindings: &TuiKeybindings,
    geometry: &BrowserGeometry,
) {
    let files = overview.row_files();
    let title = match &files {
        RowFiles::Listed(list) => format!(
            " FILES {}/{}{} ",
            overview
                .files
                .matches()
                .iter()
                .filter(|item| matches!(overview.file_entries[**item], FileEntry::File(_)))
                .count(),
            list.totals().files,
            match overview.files_sort {
                gtl_models::settings::DiffFilesSort::Path => "",
                gtl_models::settings::DiffFilesSort::Changes => " · by changes",
            }
        ),
        RowFiles::Loading | RowFiles::Failed(_) | RowFiles::Unavailable => " FILES ".to_owned(),
    };
    let chrome = BrowserChrome {
        title,
        placeholder: "Filter files…",
        empty: match files {
            RowFiles::Loading => "Loading files…",
            RowFiles::Failed(message) => message,
            RowFiles::Listed(_) if !overview.files.filter().is_empty() => "No matching files",
            RowFiles::Listed(_) | RowFiles::Unavailable => "No changed files",
        },
        focused: overview.focus == Panel::Files,
        filter_focused: matches!(overview.mode, Mode::Filter(Panel::Files)),
    };
    let rows_max = geometry.item_rows_max();
    browser::draw(
        frame,
        theme,
        keybindings,
        &overview.files,
        geometry,
        &chrome,
        |item| cached_item(&overview.file_lines, item, rows_max),
    );
}

fn cached_item(lines: &WrappedLines, item: usize, rows_max: usize) -> ListItem<'static> {
    let mut lines = lines.items.get(item).cloned().unwrap_or_default();
    lines.truncate(rows_max);
    ListItem::new(Text::from(lines))
}

/// A collapsed panel's one-row heading, which focuses it when clicked.
fn heading(overview: &Overview, panel: Panel, theme: &ThemeStyles) -> Line<'static> {
    let mut spans = vec![Span::styled(" ▸ ", theme.accent_bold)];
    match panel {
        Panel::Commits => spans.push(Span::styled(
            format!("COMMITS {}", commit_total(overview)),
            theme.accent_bold,
        )),
        Panel::Files => {
            spans.push(Span::styled("FILES", theme.accent_bold));
            if let RowFiles::Listed(list) = overview.row_files() {
                spans.push(Span::raw(" "));
                spans.extend(stats_spans(list, theme));
            }
        }
    }
    Line::from(spans)
}

fn stats_spans(list: &FileList, theme: &ThemeStyles) -> Vec<Span<'static>> {
    let totals = list.totals();
    vec![
        Span::styled(format!("+{}", totals.added), theme.added),
        Span::styled(format!(" −{}", totals.removed), theme.removed),
        Span::styled(
            format!("{SEPARATOR}{}", files_label(totals.files.value())),
            theme.muted,
        ),
    ]
}

/// Spans cut to `width` columns, the first one that overflows ending in an ellipsis.
fn fit_spans(spans: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let mut used = 0;
    let mut fitted = Vec::with_capacity(spans.len());
    for span in spans {
        let span_width = span.content.width();
        if used + span_width <= width {
            used += span_width;
            fitted.push(span);
            continue;
        }
        let rest = browser::fit(&span.content, width - used, Ellipsis::Trailing);
        fitted.push(Span::styled(rest, span.style));
        break;
    }
    Line::from(fitted)
}

fn row_lines(
    row: OverviewRow,
    sections: &[Section],
    history: Option<&OverviewHistory>,
    width: usize,
    theme: &ThemeStyles,
) -> Vec<Line<'static>> {
    let section = &sections[row.section()];
    match row {
        OverviewRow::Header { .. } => vec![header_line(section, width, theme)],
        OverviewRow::Uncommitted { .. } => {
            let mut lines = vec![Line::styled(
                browser::fit("Uncommitted changes", width, Ellipsis::Trailing),
                theme.text_bold,
            )];
            if let Some(list) = section
                .content()
                .and_then(|content| content.uncommitted.as_ref())
            {
                lines.push(fit_spans(stats_spans(list, theme), width));
            }
            lines
        }
        OverviewRow::Commit { .. } | OverviewRow::History { .. } => {
            let Some(summary) = rows::commit(row, sections, history) else {
                return vec![Line::default()];
            };
            let files = match rows::files(row, sections, history) {
                RowFiles::Listed(list) => Some(list),
                RowFiles::Loading | RowFiles::Failed(_) | RowFiles::Unavailable => None,
            };
            let pushed = match row {
                OverviewRow::Commit { commit, .. } => {
                    section.pushed_from().is_some_and(|from| commit >= from)
                }
                _ => false,
            };
            commit_lines(summary, files, pushed, width, theme)
        }
        OverviewRow::MoreCommits { .. } => {
            let unlisted = section
                .content()
                .map_or(0, super::section::SectionContent::unlisted_commits);
            muted_lines(
                &format!(
                    "… {unlisted} more {} not listed",
                    if unlisted == 1 { "commit" } else { "commits" }
                ),
                width,
                theme.muted,
            )
        }
        OverviewRow::Notice { .. } => match &section.state {
            SectionState::Loading => muted_lines("Loading…", width, theme.muted),
            SectionState::Failed(message) => muted_lines(message, width, theme.removed),
            SectionState::Loaded(_) => muted_lines("Nothing pending", width, theme.muted),
        },
    }
}

fn muted_lines(text: &str, width: usize, style: Style) -> Vec<Line<'static>> {
    text.lines()
        .flat_map(|line| wrap_lines(line, width))
        .map(|line| Line::styled(line, style))
        .collect()
}

fn header_line(section: &Section, width: usize, theme: &ThemeStyles) -> Line<'static> {
    let mut spans = vec![Span::styled(section.name(), theme.accent_bold)];
    if let Some(content) = section.content() {
        let mut details = content.branch.clone().into_iter().collect::<Vec<_>>();
        if matches!(section.source, SectionSource::Repository(_)) {
            details.extend(commit_counts(section, content));
        }
        details.push(String::new());
        spans.push(Span::styled(
            format!("{SEPARATOR}{}", details.join(SEPARATOR)),
            theme.muted,
        ));
        let totals = content.changes.totals();
        spans.push(Span::styled(format!("+{}", totals.added), theme.added));
        spans.push(Span::styled(format!(" −{}", totals.removed), theme.removed));
    }
    fit_spans(spans, width)
}

/// The subject, a stats line marking a pushed commit, and the full body, each wrapped to
/// `width`.
fn commit_lines(
    summary: &ViewerCommitSummary,
    files: Option<&FileList>,
    pushed: bool,
    width: usize,
    theme: &ThemeStyles,
) -> Vec<Line<'static>> {
    let mut lines = wrap_lines(&summary.subject, width)
        .into_iter()
        .map(|line| Line::styled(line, theme.text_bold))
        .collect::<Vec<_>>();
    let mut stats = files.map_or_else(Vec::new, |list| {
        let mut spans = stats_spans(list, theme);
        spans.push(Span::styled(SEPARATOR, theme.muted));
        spans
    });
    stats.push(Span::styled(
        summary.id.abbreviated(CommitIdAbbreviation::TenCharacters),
        theme.accent,
    ));
    if pushed {
        stats.push(Span::styled(push::PUSHED_MARK, theme.added));
    }
    if summary.is_merge {
        stats.push(Span::styled(" merge", theme.text));
    }
    stats.push(Span::styled(
        format!(" {}", summary.committed_at.display_minute()),
        theme.muted,
    ));
    lines.push(fit_spans(stats, width));
    for line in summary.body.lines() {
        if line.is_empty() {
            lines.push(Line::default());
        } else {
            lines.extend(
                wrap_lines(line, width)
                    .into_iter()
                    .map(|line| Line::styled(line, theme.muted)),
            );
        }
    }
    lines
}

fn file_lines(
    entry: FileEntry,
    list: Option<&FileList>,
    width: usize,
    theme: &ThemeStyles,
) -> Vec<Line<'static>> {
    let index = match entry {
        FileEntry::File(index) => index,
        FileEntry::Unlisted(count) => {
            return muted_lines(
                &format!(
                    "… {count} more {} not listed",
                    if count == 1 { "file" } else { "files" }
                ),
                width,
                theme.muted,
            );
        }
    };
    let Some(file) = list.and_then(|list| list.files().get(index)) else {
        return vec![Line::default()];
    };
    let (status, status_style) = theme.file_status(file.status);
    let changes = match file.lines {
        TerminalLineChanges::Text { added, removed } => vec![
            Span::styled(format!("+{added}"), theme.added),
            Span::styled(format!(" −{removed}"), theme.removed),
        ],
        TerminalLineChanges::Binary => vec![Span::styled("binary", theme.muted)],
    };
    let changes_width = changes.iter().map(Span::width).sum::<usize>();
    let indent = status.width();
    let path_width = width.saturating_sub(indent + changes_width + 1).max(1);
    let mut lines = wrap_lines(&file.path, path_width)
        .into_iter()
        .enumerate()
        .map(|(row, path)| {
            Line::from(vec![
                if row == 0 {
                    Span::styled(status, status_style)
                } else {
                    Span::raw(" ".repeat(indent))
                },
                Span::styled(path, theme.text_bold),
            ])
        })
        .collect::<Vec<_>>();
    if let Some(first) = lines.first_mut() {
        let padding = width.saturating_sub(first.width() + changes_width);
        first.spans.push(Span::raw(" ".repeat(padding)));
        first.spans.extend(changes);
    }
    lines
}
