use gtl_models::{
    projects::{catalogue::ProjectStatusFilter, scope::ProjectScopeFilter},
    tui_keybindings::{TuiKeybindingAction, TuiKeybindings},
};
use gtl_wire::viewer::projects::ViewerProject;
use ratatui::{
    Frame,
    layout::{Alignment, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, BorderType, Paragraph},
};
use unicode_width::UnicodeWidthStr as _;

use super::{
    CONTROLS, Mode, Projects, filter_name,
    rows::{self, DescribeFailure, Tone},
    sort_name,
};
use crate::{
    browser::{self, Ellipsis},
    chrome::{self, Page},
    dialog,
    document::printable,
    help,
    push::PushProgress,
    screen::Target,
    status,
    theme::ThemeStyles,
};

pub(in crate::projects) const ROW_HEIGHT: u16 = 2;
const PAUSED_TAG: &str = "  ⏸ Paused";
const SEPARATOR: &str = " · ";

impl Projects {
    pub fn prepare_frame(&mut self, area: Rect, keybindings: &TuiKeybindings) {
        let status_height = if self.push_progress.is_running() {
            PushProgress::height(area.height)
        } else {
            status::height(&self.status, area.width, area.height)
        };
        self.page_layout = Page::new(area, keybindings, &CONTROLS, self.exit, status_height);
        self.targets.clear();
        if self.page_layout.is_too_small() {
            return;
        }
        self.list = Block::bordered().inner(self.page_layout.body);
        let count = self.projects().len();
        let visible = self.visible_rows();
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + visible {
            self.scroll = self.selected + 1 - visible;
        }
        self.scroll = self.scroll.min(count.saturating_sub(visible));
        if matches!(self.mode, Mode::List) {
            for (row, index) in (self.scroll..count.min(self.scroll + visible)).enumerate() {
                let offset = u16::try_from(row).unwrap_or(u16::MAX) * ROW_HEIGHT;
                let area = Rect::new(
                    self.list.x,
                    self.list.y.saturating_add(offset),
                    self.list.width,
                    ROW_HEIGHT,
                )
                .intersection(self.list);
                self.targets.push((area, Target::Row(index)));
            }
        }
        self.page_layout.push_control_targets(&mut self.targets);
        match &mut self.mode {
            Mode::Editor(editor) => {
                editor.place(area);
                self.targets.clear();
                editor.push_targets(&mut self.targets);
            }
            Mode::Push(dialog) => {
                dialog.place(area, keybindings);
                self.targets.clear();
                dialog.push_targets(&mut self.targets);
            }
            Mode::List | Mode::Help { .. } => {}
        }
    }
}

pub(crate) fn draw(
    frame: &mut Frame<'_>,
    projects: &Projects,
    theme: &ThemeStyles,
    keybindings: &TuiKeybindings,
    help_text: &str,
    describe_failure: DescribeFailure,
) {
    frame.render_widget(Block::new().style(theme.background), frame.area());
    let page = &projects.page_layout;
    if page.is_too_small() {
        chrome::draw_too_small(frame, keybindings);
        return;
    }
    chrome::draw_header(
        frame,
        theme,
        page.header,
        "PROJECTS",
        (&summary(projects), Ellipsis::Trailing),
    );
    match &projects.mode {
        Mode::Help { offset } => chrome::draw_help(frame, theme, page.body, help_text, *offset),
        _ => list(frame, projects, theme, keybindings, describe_failure),
    }
    let idle = projects.selected_project().map_or_default(|project| {
        Line::styled(
            browser::fit(
                &format!(" {}", printable(&project.path.to_string())),
                usize::from(page.status.width),
                Ellipsis::Leading,
            ),
            theme.muted,
        )
    });
    if projects.push_progress.is_running() {
        projects.push_progress.draw(frame, page.status, theme);
    } else {
        chrome::draw_status(frame, theme, page.status, &projects.status, idle);
    }
    chrome::draw_buttons(
        frame,
        theme,
        &page.buttons,
        projects.hover,
        |action| match action {
            TuiKeybindingAction::FilterProjects => projects.filter != ProjectStatusFilter::Active,
            TuiKeybindingAction::ToggleProjectScope => projects.scope == ProjectScopeFilter::All,
            TuiKeybindingAction::Help => matches!(projects.mode, Mode::Help { .. }),
            _ => false,
        },
    );
    match &projects.mode {
        Mode::Editor(editor) => editor.draw(frame, theme, projects.hover),
        Mode::Push(dialog) => dialog::draw(frame, theme, projects.hover, dialog),
        Mode::List | Mode::Help { .. } => {}
    }
}

fn summary(projects: &Projects) -> String {
    let filter = filter_name(projects.filter);
    let sort = sort_name(projects.sort);
    match &projects.page {
        Some(page) => format!(
            "{filter} · {} {}{} · by {sort}{}",
            page.total(),
            if page.total() == 1 {
                "project"
            } else {
                "projects"
            },
            if page.scoped() { " in scope" } else { "" },
            if projects.loading {
                " · ◌ loading"
            } else {
                ""
            }
        ),
        None => format!("{filter} · by {sort} · ◌ loading"),
    }
}

fn list(
    frame: &mut Frame<'_>,
    projects: &Projects,
    theme: &ThemeStyles,
    keybindings: &TuiKeybindings,
    describe_failure: DescribeFailure,
) {
    let title = projects.page.as_ref().map_or_else(String::new, |page| {
        let first = page.count_before() + 1;
        let shown = u32::try_from(page.projects().len()).unwrap_or(u32::MAX);
        if shown == 0 {
            String::new()
        } else {
            format!(
                " {first}–{} of {} ",
                page.count_before() + shown,
                page.total()
            )
        }
    });
    frame.render_widget(
        Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(theme.border)
            .title(Line::styled(title, theme.muted)),
        projects.page_layout.body,
    );
    if projects.projects().is_empty() {
        let message = match (&projects.page, projects.filter) {
            (None, _) => "\nLoading projects…".to_owned(),
            (Some(page), filter) if page.scoped() => format!(
                "\nNo {} projects in the default scope\n\n{}.",
                match filter {
                    ProjectStatusFilter::Active => "active",
                    ProjectStatusFilter::Paused => "paused",
                    ProjectStatusFilter::All => "managed",
                },
                help::every_project_hint(keybindings)
            ),
            (Some(_), ProjectStatusFilter::Active) => {
                "\nNo active projects\n\nAdd projects with gtl project add or the desktop viewer."
                    .to_owned()
            }
            (Some(_), ProjectStatusFilter::Paused) => "\nNo paused projects".to_owned(),
            (Some(_), ProjectStatusFilter::All) => {
                "\nNo managed projects\n\nAdd projects with gtl project add or the desktop viewer."
                    .to_owned()
            }
        };
        frame.render_widget(
            Paragraph::new(message)
                .alignment(Alignment::Center)
                .style(theme.muted),
            projects.list,
        );
        return;
    }
    for &(area, target) in &projects.targets {
        let Target::Row(index) = target else {
            continue;
        };
        let Some(project) = projects.projects().get(index) else {
            continue;
        };
        let record = projects.statuses.get(&project.id);
        let style = if index == projects.selected {
            theme.selected
        } else {
            Style::default()
        };
        let lines = project_lines(
            project,
            rows::tone(record),
            &rows::row(record, describe_failure),
            usize::from(area.width),
            theme,
        );
        frame.render_widget(Paragraph::new(lines.to_vec()).style(style), area);
    }
}

fn project_lines(
    project: &ViewerProject,
    tone: Tone,
    row: &rows::ProjectRow,
    width: usize,
    theme: &ThemeStyles,
) -> [Line<'static>; 2] {
    let paused = rows::is_paused(project);
    let tag = if paused { PAUSED_TAG } else { "" };
    let ahead = if row.ahead.is_empty() {
        String::new()
    } else {
        format!(" {} ", row.ahead)
    };
    let name_width = width.saturating_sub(3 + tag.width() + ahead.width()).max(1);
    let name = browser::fit(
        &printable(project.name.as_ref()),
        name_width,
        Ellipsis::Trailing,
    );
    let padding = width.saturating_sub(3 + name.width() + tag.width() + ahead.width());
    let tone_style = match tone {
        Tone::Clean => theme.added,
        Tone::Pending => theme.accent_bold,
        Tone::Warning | Tone::Absent => theme.removed,
        Tone::Loading | Tone::Stale => theme.muted,
    };
    let first = Line::from(vec![
        Span::raw(" "),
        Span::styled(tone.glyph(), tone_style),
        Span::raw(" "),
        Span::styled(name, if paused { theme.muted } else { theme.text_bold }),
        Span::styled(tag, theme.muted),
        Span::raw(" ".repeat(padding)),
        Span::styled(ahead, theme.muted),
    ]);
    let details = [
        project.id.to_string(),
        row.branch.clone(),
        row.changes.clone(),
        if row.warning.is_empty() {
            row.review.clone()
        } else {
            row.warning.clone()
        },
    ]
    .into_iter()
    .filter(|detail| !detail.is_empty())
    .map(|detail| printable(&detail))
    .collect::<Vec<_>>()
    .join(SEPARATOR);
    let second = Line::styled(
        browser::fit(&format!("   {details}"), width, Ellipsis::Trailing),
        if row.warning.is_empty() {
            theme.muted
        } else {
            theme.removed
        },
    );
    [first, second]
}
