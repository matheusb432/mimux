use mimux_client::local_server::pet_control;
use mimux_models::{
    PROFILE_PROJECTS_MAX, TerminalTabTitleMode,
    ghostty::{
        DesktopWindow,
        config::{CustomShaderAnimation, ShaderFrameRate},
    },
    rgb_color::RgbColor,
};
use mimux_wire::{
    ghostty::{SessionEntry, State},
    usage_display::{SidebarAgentRows, SidebarSubagentMark, SidebarUsageWindows},
};
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Alignment, Constraint, Flex, Layout, Margin, Position, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, BorderType, Clear, Padding, Paragraph, Scrollbar, ScrollbarOrientation,
        ScrollbarState, Wrap,
    },
};

use super::{
    Connected, Field, Focus, Notice, Picker, Section, Target, cursor_demo,
    keymap::{KeyChord, PickerCommand},
    profile_projects::{Membership, ProfileProjectsEditor, ProjectEntry},
    search::SessionMatch,
    shaders::ShaderRow,
    usage::UsageRow,
};

const ACCENT: Color = Color::Rgb(238, 167, 90);
const ON_ACCENT: Color = Color::Rgb(28, 24, 20);
const SELECTION_BACKGROUND: Color = Color::Rgb(56, 47, 40);
const HOVER_BACKGROUND: Color = Color::Rgb(32, 32, 30);
const SELECTION_FOREGROUND: Color = Color::Rgb(246, 238, 228);
const SELECTION_MUTED: Color = Color::Rgb(176, 162, 148);
const KEYCAP_BACKGROUND: Color = Color::Rgb(68, 60, 52);
const KEYCAP_FOREGROUND: Color = Color::Rgb(242, 232, 220);
const DANGER_BUTTON: Color = Color::Rgb(226, 98, 92);
const SHADER_ROLE: Color = Color::Rgb(223, 191, 255);
const SHADER_ACTIVE: Color = Color::Rgb(255, 204, 102);
const LIVE_PREVIEW_BADGE: Color = Color::Rgb(242, 135, 121);
const MUTED: Color = Color::DarkGray;
const LABEL: Color = Color::Gray;
const SUCCESS: Color = Color::Green;
const WARNING: Color = Color::Yellow;
const DANGER: Color = Color::Red;
const INFO: Color = Color::Cyan;
const SPINNER_FRAMES: [&str; 4] = ["◐", "◓", "◑", "◒"];
const SCREEN_WIDTH_MIN: u16 = 38;
const SCREEN_HEIGHT_MIN: u16 = 12;
/// Below this height the picker drops its spacer rows.
const ROOMY_HEIGHT_MIN: u16 = 22;
const FOOTER_ROWS_MAX: usize = 2;
const STATUS_ROWS_MAX: u16 = 3;
const CHIP_GAP: &str = "  ";
const TAB_GAP: u16 = 1;
const SELECTION_MARKER_WIDTH: u16 = 2;
const SESSION_NAME_WIDTH_MIN: u16 = 8;
const SESSION_NAME_WIDTH_MAX: u16 = 28;
const SESSION_STATUS_WIDTH: u16 = 15;
const SESSIONS_PROJECT_WIDTH_MIN: u16 = 52;
const PROJECT_NAME_WIDTH_MIN: u16 = 8;
const PROJECT_NAME_WIDTH_MAX: u16 = 24;
const PROJECT_POSITION_WIDTH: u16 = 2;
const PROJECT_ACTION_WIDTH: u16 = 8;
const PROFILE_PROJECTS_LINK: &str = "projects ›";
const APPEARANCE_VALUE_WIDTH_MAX: u16 = 24;
const APPEARANCE_SOURCE_WIDTH: u16 = 10;
const APPEARANCE_LABEL_WIDTH: u16 = 12;
const APPEARANCE_ARROW_WIDTH: u16 = 2;
const ASK_LABEL_WIDTH: u16 = 8;
const APPEARANCE_COLUMN_GAPS: u16 = 4;
const USAGE_HARNESS_WIDTH: u16 = 6;
const USAGE_CHOICE_WIDTH: u16 = 17;
/// Gaps between a usage row's name, maker, arrows, choice, and status.
const USAGE_COLUMN_GAPS: u16 = 5;
const CONFIRMATION_WIDTH_MAX: u16 = 54;
const CONFIRMATION_HEIGHT: u16 = 9;

struct SearchField<'a> {
    query: &'a str,
    placeholder: &'a str,
    shown: usize,
    total: usize,
    /// Names the items in the unfiltered count, such as `sessions`.
    noun: &'a str,
}

struct Chip {
    keys: String,
    label: String,
    command: Option<PickerCommand>,
}

impl Chip {
    fn width(&self) -> u16 {
        text_width(&self.keys) + 3 + text_width(&self.label)
    }

    fn spans(&self) -> [Span<'static>; 3] {
        [
            keycap(&self.keys),
            Span::raw(" "),
            Span::styled(self.label.clone(), Style::new().fg(LABEL)),
        ]
    }
}

/// How a session row reads, from its saved tab, multiplexer, and host state.
#[derive(Clone, Copy)]
enum SessionStatus {
    Available,
    Detached,
    Open,
    /// A remote tab whose host did not answer its latest listing.
    Reconnecting,
    /// A remote session whose host did not answer its latest listing.
    Unreachable,
    Running,
    Idle,
}

impl SessionStatus {
    fn from_entry(entry: &SessionEntry, state: &State) -> Self {
        let offline = super::offline_host(state, entry).is_some();
        if !entry.in_profile {
            Self::Available
        } else if super::is_detached(state, entry) {
            Self::Detached
        } else if super::has_tab(state, entry) {
            if offline {
                Self::Reconnecting
            } else {
                Self::Open
            }
        } else if offline {
            Self::Unreachable
        } else if entry.live {
            Self::Running
        } else {
            Self::Idle
        }
    }

    const fn badge(self) -> (&'static str, Color) {
        match self {
            Self::Available => ("outside profile", MUTED),
            Self::Detached => ("◌ detached", WARNING),
            Self::Open => ("● open", SUCCESS),
            Self::Reconnecting => ("◌ reconnecting", WARNING),
            Self::Unreachable => ("◌ offline", MUTED),
            Self::Running => ("▸ running", INFO),
            Self::Idle => ("○ new", MUTED),
        }
    }

    /// Names what Enter does, since opening a session that is not running on a reachable host
    /// starts it.
    const fn verb(self, entry_starts: bool) -> &'static str {
        if matches!(self, Self::Available) {
            return "↵ add & open";
        }
        if entry_starts {
            return "↵ start";
        }
        match self {
            Self::Detached => "↵ reattach",
            Self::Open | Self::Reconnecting => "↵ switch",
            Self::Running | Self::Idle | Self::Unreachable | Self::Available => "↵ attach",
        }
    }

    const fn has_tab(self) -> bool {
        matches!(self, Self::Open | Self::Detached | Self::Reconnecting)
    }
}

const HOST_OFFER_MARK: &str = "+ ";
const OFFER_HOST_PREVIOUS: &str = "◀ ";
const OFFER_HOST_NEXT: &str = " ▶ ";

/// Labels a remote session with its host, as desktop tab titles do, and a host offer as
/// `+ host: session`, or `+ ◀ host ▶ session` when it can switch hosts.
fn session_label_width(entry: &SessionEntry, matched: &SessionMatch) -> u16 {
    let offer_width = if entry.host_offer {
        text_width(HOST_OFFER_MARK)
    } else {
        0
    };
    let host_width = entry.host.as_ref().map_or(0, |host| {
        if cycles_offer_hosts(matched) {
            text_width(OFFER_HOST_PREVIOUS) + text_width(host) + text_width(OFFER_HOST_NEXT)
        } else {
            text_width(host) + 2
        }
    });
    offer_width + host_width + text_width(&entry.session)
}

const fn cycles_offer_hosts(matched: &SessionMatch) -> bool {
    matched.offer_rows.len() > 1
}

/// Returns the row's label in `name` and, for an offer that can switch hosts, the areas of its
/// previous and next arrows.
fn session_row_label(
    entry: &SessionEntry,
    matched: &SessionMatch,
    name: Rect,
    selected: bool,
) -> (Line<'static>, Vec<(Rect, bool)>) {
    let mut label = Vec::new();
    let mut arrows = Vec::new();
    if entry.host_offer {
        label.push(Span::styled(HOST_OFFER_MARK, Style::new().fg(ACCENT)));
    }
    if let Some(host) = &entry.host {
        let host_spans = highlight(host, &matched.host_positions, Style::new().fg(INFO));
        if cycles_offer_hosts(matched) {
            let arrow = Style::new().fg(if selected { ACCENT } else { MUTED });
            let previous_x = name.x + text_width(HOST_OFFER_MARK);
            let next_x = previous_x + text_width(OFFER_HOST_PREVIOUS) + text_width(host);
            for (x, forward) in [(previous_x, false), (next_x, true)] {
                arrows.push((Rect::new(x, name.y, 2, 1).intersection(name), forward));
            }
            label.push(Span::styled(OFFER_HOST_PREVIOUS, arrow));
            label.extend(host_spans);
            label.push(Span::styled(OFFER_HOST_NEXT, arrow));
        } else {
            label.extend(host_spans);
            label.push(Span::styled(": ", Style::new().fg(INFO)));
        }
    }
    let name_style = if selected {
        Style::new().bold()
    } else {
        Style::new()
    };
    label.extend(highlight(
        &entry.session,
        &matched.session_positions,
        name_style,
    ));
    (Line::from(label), arrows)
}

impl Picker {
    pub(super) fn render(&mut self, frame: &mut Frame<'_>) {
        self.targets.clear();
        let area = frame.area();
        if area.width < SCREEN_WIDTH_MIN || area.height < SCREEN_HEIGHT_MIN {
            frame.render_widget(
                Paragraph::new("Enlarge this window to use the desktop picker.")
                    .wrap(Wrap { trim: true }),
                area,
            );
            return;
        }
        let roomy = area.height >= ROOMY_HEIGHT_MIN;
        let horizontal_margin = if area.width >= 60 { 2 } else { 1 };
        let area = area.inner(Margin::new(horizontal_margin, u16::from(roomy)));
        let footer = wrap_chips(self.chips(), area.width);
        let footer_height = u16::try_from(footer.len()).unwrap_or(u16::MAX);
        let status_line = self.status_line();
        let status_height = u16::try_from(status_line.width())
            .unwrap_or(u16::MAX)
            .div_ceil(area.width)
            .clamp(1, STATUS_ROWS_MAX);
        let [header, _, body, status, footer_area] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(u16::from(roomy)),
            Constraint::Min(4),
            Constraint::Length(status_height),
            Constraint::Length(footer_height),
        ])
        .areas(area);
        self.render_header(frame, header);
        if self.desktop.is_some() {
            let [tabs, _, content] = Layout::vertical([
                Constraint::Length(2),
                Constraint::Length(u16::from(roomy)),
                Constraint::Min(2),
            ])
            .areas(body);
            self.render_tabs(frame, tabs);
            if self.shader_editor.is_some() || self.projects_editor.is_some() {
                self.targets.clear();
            }
            match self.section {
                _ if self.shader_editor.is_some() => self.render_shader_editor(frame, content),
                _ if self.projects_editor.is_some() => self.render_profile_projects(frame, content),
                Section::Sessions => self.render_sessions(frame, content),
                Section::Profiles => self.render_profiles(frame, content),
                Section::Appearance => self.render_appearance(frame, content),
                Section::Usage => self.render_usage(frame, content),
                Section::Pet => self.render_pet(frame, content),
                Section::Ask => self.render_ask(frame, content),
            }
        } else {
            self.render_disconnected(frame, body);
        }
        frame.render_widget(
            Paragraph::new(status_line).wrap(Wrap { trim: true }),
            status,
        );
        self.render_footer(frame, footer_area, footer);
        self.render_kill_confirmation(frame);
        self.render_hover(frame);
    }

    fn render_hover(&self, frame: &mut Frame<'_>) {
        let Some((area, _)) = self.hovered_target() else {
            return;
        };
        for position in area.positions() {
            let cell = &mut frame.buffer_mut()[position];
            cell.bg = match cell.bg {
                Color::Rgb(red, green, blue) => Color::Rgb(
                    red.saturating_add(8),
                    green.saturating_add(8),
                    blue.saturating_add(8),
                ),
                _ => HOVER_BACKGROUND,
            };
        }
    }

    fn spinner(&self) -> &'static str {
        SPINNER_FRAMES[self.animation_frame % SPINNER_FRAMES.len()]
    }

    fn keycap_text(&self, command: PickerCommand) -> Option<String> {
        self.working_key(command).map(KeyChord::keycap)
    }

    fn render_header(&self, frame: &mut Frame<'_>, area: Rect) {
        let [title, badge] =
            Layout::horizontal([Constraint::Min(0), Constraint::Length(16)]).areas(area);
        let spans = match &self.desktop {
            Some(desktop) => {
                let profile = desktop
                    .state
                    .catalog
                    .profiles
                    .iter()
                    .find(|profile| profile.id == desktop.state.profile);
                let color = profile
                    .and_then(|profile| terminal_color(&profile.color))
                    .unwrap_or(ACCENT);
                let name = profile.map_or("missing profile", |profile| profile.name.as_str());
                let open = desktop.state.tabs.len() + desktop.state.remote_tabs.len();
                let running = desktop
                    .state
                    .catalog
                    .sessions
                    .iter()
                    .filter(|entry| entry.in_profile && entry.live)
                    .count();
                vec![
                    Span::styled("◆ ", Style::new().fg(color)),
                    Span::styled(name.to_owned(), Style::new().bold()),
                    Span::styled(
                        format!("   {open} open · {running} running"),
                        Style::new().fg(MUTED),
                    ),
                ]
            }
            None => vec![
                Span::styled("◆ ", Style::new().fg(ACCENT)),
                Span::styled("Desktop", Style::new().bold()),
            ],
        };
        frame.render_widget(Line::from(spans), title);
        let (symbol, label, color) = match &self.desktop {
            None if self.starting_desktop => (self.spinner(), "starting", WARNING),
            None => ("○", "not running", DANGER),
            Some(desktop) if !desktop.state.connected => ("◌", "reconnecting", WARNING),
            Some(_) => ("●", "synced", SUCCESS),
        };
        frame.render_widget(
            Line::from(vec![
                Span::styled(format!("{symbol} "), Style::new().fg(color)),
                Span::styled(label, Style::new().fg(color)),
            ])
            .right_aligned(),
            badge,
        );
    }

    fn render_tabs(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let [labels, rule] =
            Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);
        frame.render_widget(
            Span::styled("─".repeat(usize::from(rule.width)), Style::new().fg(MUTED)),
            rule,
        );
        let titles_width = Section::ALL
            .into_iter()
            .map(|section| text_width(section.title()) + TAB_GAP)
            .sum::<u16>()
            .saturating_sub(TAB_GAP);
        let compact = titles_width > labels.width;
        let padding =
            if usize::from(titles_width) + 2 * Section::ALL.len() <= usize::from(labels.width) {
                " "
            } else {
                ""
            };
        let mut x = labels.x;
        for section in Section::ALL {
            let title = if compact && section == Section::Appearance {
                "Look"
            } else {
                section.title()
            };
            let label = format!("{padding}{title}{padding}");
            let width = text_width(&label);
            let label_area = Rect::new(x, labels.y, width, 1).intersection(labels);
            let selected = section == self.section;
            let style = match (selected, self.focus) {
                (true, Focus::Tabs) => Style::new().bg(ACCENT).fg(ON_ACCENT).bold(),
                (true, Focus::Content) => Style::new().fg(ACCENT).bold(),
                (false, _) => Style::new().fg(LABEL),
            };
            frame.render_widget(Span::styled(label, style), label_area);
            if selected {
                frame.render_widget(
                    Span::styled("━".repeat(usize::from(width)), Style::new().fg(ACCENT)),
                    Rect::new(x, rule.y, width, 1).intersection(rule),
                );
            }
            self.targets.push((
                Rect::new(x, area.y, width + TAB_GAP, area.height).intersection(area),
                Target::Section(section),
            ));
            x = x.saturating_add(width + TAB_GAP);
        }
    }

    /// Lays out the rows that fit, scrolling to keep the selection visible, and makes each one
    /// clickable. Each returned area excludes the selection marker and scrollbar columns.
    fn visible_rows(&mut self, frame: &mut Frame<'_>, area: Rect) -> Vec<(usize, Rect, bool)> {
        let count = self.row_count(self.section);
        let index = self.section.index();
        let selected = self.selected_row();
        let visible = usize::from(area.height);
        let offset = scroll_offset(self.scroll_offsets[index], selected, visible, count);
        self.scroll_offsets[index] = offset;
        let rows_area = render_scrollbar(frame, area, count, offset);
        let focused = self.focus == Focus::Content;
        let marker_color = if focused { ACCENT } else { MUTED };
        let mut rows = Vec::new();
        for (row, row_area) in (offset..count).zip(rows_area.rows()) {
            self.targets.push((row_area, Target::Row(row)));
            let is_selected = row == selected;
            if is_selected && focused {
                frame.buffer_mut().set_style(
                    row_area,
                    Style::new()
                        .bg(SELECTION_BACKGROUND)
                        .fg(SELECTION_FOREGROUND),
                );
            }
            let [marker, content] = Layout::horizontal([
                Constraint::Length(SELECTION_MARKER_WIDTH),
                Constraint::Min(0),
            ])
            .areas(row_area);
            if is_selected {
                frame.render_widget(Span::styled("▌", Style::new().fg(marker_color)), marker);
            }
            rows.push((row, content, is_selected && focused));
        }
        rows
    }

    fn render_search(&mut self, frame: &mut Frame<'_>, area: Rect, field: &SearchField<'_>) {
        let SearchField {
            query,
            placeholder,
            shown,
            total,
            noun,
        } = *field;
        let focused = self.focus == Focus::Content && self.kill_pending.is_none();
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(if focused { ACCENT } else { MUTED }));
        let inner = block.inner(area).inner(Margin::new(1, 0));
        frame.render_widget(block, area);
        self.targets.push((area, Target::Search));
        let count = if query.trim().is_empty() {
            format!("{total} {noun}")
        } else {
            format!("{shown} of {total}")
        };
        let [prompt, text, count_area] = Layout::horizontal([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(text_width(&count)),
        ])
        .spacing(1)
        .areas(inner);
        frame.render_widget(Span::styled("❯", Style::new().fg(ACCENT).bold()), prompt);
        if query.is_empty() {
            frame.render_widget(
                Span::styled(
                    placeholder.to_owned(),
                    Style::new().fg(MUTED).add_modifier(Modifier::ITALIC),
                ),
                text,
            );
        }
        let query_area = Rect {
            width: text.width.saturating_sub(1),
            ..text
        };
        let query_width = text_width(query);
        let query_line = Line::styled(query, Style::new().bold());
        frame.render_widget(
            if query_width > query_area.width {
                query_line.right_aligned()
            } else {
                query_line
            },
            query_area,
        );
        frame.render_widget(
            Line::styled(count, Style::new().fg(MUTED)).right_aligned(),
            count_area,
        );
        if focused && text.width > 0 {
            frame.set_cursor_position(Position::new(
                text.x.saturating_add(query_width.min(query_area.width)),
                text.y,
            ));
        }
    }

    fn render_session_search(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        shown: usize,
        total: usize,
    ) {
        let query = self.query.clone();
        self.render_search(
            frame,
            area,
            &SearchField {
                query: &query,
                placeholder: "Type a session name",
                shown,
                total,
                noun: "sessions",
            },
        );
    }

    fn render_sessions(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let Some(desktop) = &self.desktop else {
            return;
        };
        let total = desktop.state.catalog.sessions.len();
        let matched_count = self.session_matches().len();
        let [search, _, list] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Length(u16::from(area.height >= 10)),
            Constraint::Min(1),
        ])
        .areas(area);
        self.render_session_search(frame, search, matched_count, total);
        if total == 0 {
            render_empty(
                frame,
                list,
                "No project sessions are available.",
                "Add or activate a project to see its sessions here.",
            );
            return;
        }
        if matched_count == 0 {
            render_empty(
                frame,
                list,
                &format!("No session matches “{}”", self.query.trim()),
                "Search a session or project, including active projects outside this profile.",
            );
            return;
        }
        let rows = self.visible_rows(frame, list);
        self.render_session_rows(frame, list.width, rows);
    }

    fn render_session_rows(
        &mut self,
        frame: &mut Frame<'_>,
        width: u16,
        rows: Vec<(usize, Rect, bool)>,
    ) {
        let Some(desktop) = &self.desktop else {
            return;
        };
        let state = &desktop.state;
        let ranked = &self.session_matches;
        let name_width = ranked
            .iter()
            .filter_map(|matched| {
                state
                    .catalog
                    .sessions
                    .get(matched.catalog_row)
                    .map(|entry| session_label_width(entry, matched))
            })
            .max()
            .unwrap_or(0)
            .clamp(SESSION_NAME_WIDTH_MIN, SESSION_NAME_WIDTH_MAX);
        let shows_project = width >= SESSIONS_PROJECT_WIDTH_MIN;
        for (row, row_area, selected) in rows {
            let Some(matched) = ranked.get(row) else {
                continue;
            };
            let Some(entry) = state.catalog.sessions.get(matched.catalog_row) else {
                continue;
            };
            let status = SessionStatus::from_entry(entry, state);
            if !entry.in_profile {
                frame.buffer_mut().set_style(row_area, Style::new().dim());
            }
            let [bar, name, project, status_area, close] = Layout::horizontal([
                Constraint::Length(1),
                Constraint::Length(name_width),
                Constraint::Fill(1),
                Constraint::Length(SESSION_STATUS_WIDTH),
                Constraint::Length(1),
            ])
            .spacing(2)
            .flex(Flex::Start)
            .areas(row_area);
            let project_color = terminal_color(&entry.color).unwrap_or(ACCENT);
            frame.render_widget(Span::styled("▍", Style::new().fg(project_color)), bar);
            let (label, arrows) = session_row_label(entry, matched, name, selected);
            frame.render_widget(label, name);
            self.targets.extend(
                arrows
                    .into_iter()
                    .map(|(area, forward)| (area, Target::Adjust { row, forward })),
            );
            if shows_project {
                frame.render_widget(
                    Line::from(highlight(
                        &entry.project_name,
                        &matched.project_positions,
                        secondary_text(selected),
                    )),
                    project,
                );
            }
            let (badge, color) = status.badge();
            let offline = super::offline_host(state, entry).is_some();
            let status_line = if selected && !(entry.host_offer && offline) {
                Line::styled(
                    status.verb(!entry.live && !offline),
                    Style::new()
                        .fg(ACCENT)
                        .bold()
                        .remove_modifier(Modifier::DIM),
                )
            } else {
                Line::styled(badge, Style::new().fg(color))
            };
            frame.render_widget(status_line, status_area);
            if status.has_tab() {
                frame.render_widget(Span::styled("✕", Style::new().fg(DANGER)), close);
                self.targets.push((close, Target::CloseSession(row)));
            }
        }
    }

    fn render_profiles(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let Some(desktop) = &self.desktop else {
            return;
        };
        let profiles = desktop.state.catalog.profiles.clone();
        let active = desktop.state.profile;
        let has_intro = area.height >= 6;
        let [intro, _, list] = Layout::vertical([
            Constraint::Length(u16::from(has_intro)),
            Constraint::Length(u16::from(has_intro)),
            Constraint::Min(1),
        ])
        .areas(area);
        frame.render_widget(
            Line::styled(
                "The desktop keeps its own profile, separate from the phone's.",
                Style::new().fg(MUTED),
            ),
            intro,
        );
        if profiles.is_empty() {
            render_empty(
                frame,
                list,
                "No profiles yet.",
                "Create one from the phone.",
            );
            return;
        }
        for (row, row_area, selected) in self.visible_rows(frame, list) {
            let Some(profile) = profiles.get(row) else {
                continue;
            };
            let is_active = profile.id == active;
            let [dot, name, link, tag] = Layout::horizontal([
                Constraint::Length(2),
                Constraint::Min(0),
                Constraint::Length(text_width(PROFILE_PROJECTS_LINK)),
                Constraint::Length(10),
            ])
            .spacing(1)
            .areas(row_area);
            let color = terminal_color(&profile.color).unwrap_or(ACCENT);
            frame.render_widget(Span::styled("◆", Style::new().fg(color)), dot);
            let name_style = if selected || is_active {
                Style::new().bold()
            } else {
                Style::new()
            };
            frame.render_widget(Span::styled(profile.name.clone(), name_style), name);
            let tag_line = if is_active {
                Line::styled("● active", Style::new().fg(ACCENT))
            } else if selected {
                Line::styled("Space use", Style::new().fg(ACCENT).bold())
            } else {
                Line::default()
            };
            frame.render_widget(tag_line.right_aligned(), tag);
            if selected || is_active {
                self.targets.push((tag, Target::SelectProfile(row)));
            }
            if selected {
                frame.render_widget(
                    Span::styled(PROFILE_PROJECTS_LINK, Style::new().fg(ACCENT)),
                    link,
                );
                self.targets.push((link, Target::EditProjects(row)));
            }
        }
    }

    fn render_profile_projects(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let Some(editor) = self.projects_editor.take() else {
            return;
        };
        let roomy = area.height >= 12;
        let [title, _, search, _, list] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(u16::from(roomy)),
            Constraint::Length(3),
            Constraint::Length(u16::from(roomy)),
            Constraint::Min(1),
        ])
        .areas(area);
        render_profile_projects_title(frame, title, &editor);
        let entries = editor.entries();
        let filter = editor.filter().to_owned();
        self.render_search(
            frame,
            search,
            &SearchField {
                query: &filter,
                placeholder: "Filter projects",
                shown: entries.len(),
                total: editor.entry_count_unfiltered(),
                noun: "projects",
            },
        );
        let mut editor = editor;
        if entries.is_empty() {
            if filter.trim().is_empty() {
                render_empty(
                    frame,
                    list,
                    "No tracked projects.",
                    "Add one with `mimux project add`.",
                );
            } else {
                render_empty(
                    frame,
                    list,
                    &format!("No project matches “{}”", filter.trim()),
                    "The filter matches names, IDs, and paths.",
                );
            }
        } else {
            self.render_profile_project_lines(frame, list, &mut editor, &entries);
        }
        self.projects_editor = Some(editor);
    }

    fn render_profile_project_lines(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        editor: &mut ProfileProjectsEditor,
        entries: &[ProjectEntry],
    ) {
        let lines = project_lines(entries);
        let selected = editor.selected_row();
        let selected_line = lines
            .iter()
            .position(|line| *line == ProjectLine::Entry(selected))
            .unwrap_or(0);
        let visible = usize::from(area.height);
        let mut offset = scroll_offset(editor.scroll_offset, selected_line, visible, lines.len());
        // Keeps a section's heading in view above its first project.
        if offset == selected_line
            && let Some(heading) = selected_line.checked_sub(1)
            && matches!(lines.get(heading), Some(ProjectLine::Heading(_)))
        {
            offset = heading;
        }
        editor.scroll_offset = offset;
        let rows_area = render_scrollbar(frame, area, lines.len(), offset);
        let name_width = entries
            .iter()
            .map(|entry| text_width(&entry.display_name))
            .max()
            .unwrap_or(0)
            .clamp(PROJECT_NAME_WIDTH_MIN, PROJECT_NAME_WIDTH_MAX);
        for (line, line_area) in lines.iter().skip(offset).zip(rows_area.rows()) {
            let ProjectLine::Entry(row) = *line else {
                render_project_note(frame, line_area, *line);
                continue;
            };
            let Some(entry) = entries.get(row) else {
                continue;
            };
            self.render_profile_project_row(
                frame,
                line_area,
                row,
                row == selected,
                entry,
                name_width,
            );
        }
    }

    fn render_profile_project_row(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        row: usize,
        selected: bool,
        entry: &ProjectEntry,
        name_width: u16,
    ) {
        self.targets.push((area, Target::ProjectRow(row)));
        if selected {
            frame.buffer_mut().set_style(
                area,
                Style::new()
                    .bg(SELECTION_BACKGROUND)
                    .fg(SELECTION_FOREGROUND),
            );
        }
        let [marker, number, bar, name, detail, action, toggle] = Layout::horizontal([
            Constraint::Length(SELECTION_MARKER_WIDTH - 1),
            Constraint::Length(PROJECT_POSITION_WIDTH),
            Constraint::Length(1),
            Constraint::Length(name_width),
            Constraint::Fill(1),
            Constraint::Length(PROJECT_ACTION_WIDTH),
            Constraint::Length(1),
        ])
        .spacing(1)
        .flex(Flex::Start)
        .areas(area);
        if selected {
            frame.render_widget(Span::styled("▌", Style::new().fg(ACCENT)), marker);
        }
        if let Some(position) = entry.position {
            frame.render_widget(
                Line::styled(
                    position.saturating_add(1).to_string(),
                    secondary_text(selected),
                )
                .right_aligned(),
                number,
            );
        }
        let color = entry
            .color
            .and_then(|color| terminal_color(&color.to_string()))
            .unwrap_or(MUTED);
        frame.render_widget(Span::styled("▍", Style::new().fg(color)), bar);
        let name_style = if selected {
            Style::new().bold()
        } else {
            Style::new()
        };
        frame.render_widget(Span::styled(entry.display_name.clone(), name_style), name);
        let identity = match &entry.path {
            Some(path) => format!("{} · {path}", entry.project_id),
            None => entry.project_id.to_string(),
        };
        frame.render_widget(Span::styled(identity, secondary_text(selected)), detail);
        let (verb, symbol, symbol_color) = match entry.membership {
            Membership::InProfile => ("↵ remove", "✕", DANGER),
            Membership::Available => ("↵ add", "+", SUCCESS),
        };
        if selected {
            frame.render_widget(
                Line::styled(verb, Style::new().fg(ACCENT).bold()).right_aligned(),
                action,
            );
        }
        frame.render_widget(Span::styled(symbol, Style::new().fg(symbol_color)), toggle);
        self.targets.push((toggle, Target::ToggleProject(row)));
    }

    fn render_appearance(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let Some(desktop) = &self.desktop else {
            return;
        };
        let values = appearance_values(desktop, self.edited_window);
        let intro_line = if desktop.owns_preview() {
            Line::styled(
                "● Previewing unsaved changes on the desktop",
                Style::new().fg(WARNING),
            )
        } else if desktop.draft != desktop.state.appearance {
            Line::styled("● Unsaved changes", Style::new().fg(WARNING))
        } else {
            Line::styled(
                "Changes preview live; values follow your Ghostty configuration until set.",
                Style::new().fg(MUTED),
            )
        };
        let has_intro = area.height >= 9;
        let rows_height = u16::try_from(Field::ALL.len()).unwrap_or(u16::MAX);
        let [intro, _, rows] = Layout::vertical([
            Constraint::Length(u16::from(has_intro)),
            Constraint::Length(u16::from(has_intro)),
            Constraint::Max(rows_height),
        ])
        .areas(area);
        frame.render_widget(intro_line, intro);
        let fixed_width =
            APPEARANCE_LABEL_WIDTH + 2 * APPEARANCE_ARROW_WIDTH + APPEARANCE_COLUMN_GAPS;
        let content_width = rows.width.saturating_sub(SELECTION_MARKER_WIDTH);
        let source_width = if content_width
            >= fixed_width + APPEARANCE_VALUE_WIDTH_MAX / 2 + APPEARANCE_SOURCE_WIDTH
        {
            APPEARANCE_SOURCE_WIDTH
        } else {
            0
        };
        let value_width = content_width
            .saturating_sub(fixed_width + source_width)
            .min(APPEARANCE_VALUE_WIDTH_MAX);
        for (row, row_area, selected) in self.visible_rows(frame, rows) {
            let (Some(field), Some((value, chosen))) = (Field::ALL.get(row), values.get(row))
            else {
                continue;
            };
            let [label, previous, value_area, next, source] = Layout::horizontal([
                Constraint::Length(APPEARANCE_LABEL_WIDTH),
                Constraint::Length(APPEARANCE_ARROW_WIDTH),
                Constraint::Length(value_width),
                Constraint::Length(APPEARANCE_ARROW_WIDTH),
                Constraint::Length(source_width),
            ])
            .flex(Flex::Start)
            .spacing(1)
            .areas(row_area);
            let label_style = if selected {
                Style::new().bold()
            } else {
                Style::new().fg(LABEL)
            };
            let arrow = Style::new().fg(if selected { ACCENT } else { MUTED });
            frame.render_widget(Span::styled(field.label(), label_style), label);
            frame.render_widget(Span::styled(" ◀", arrow), previous);
            let value_style = if *chosen {
                Style::new().fg(ACCENT).bold()
            } else {
                Style::new().bold()
            };
            frame.render_widget(
                Line::styled(value.clone(), value_style).centered(),
                value_area,
            );
            frame.render_widget(Span::styled("▶ ", arrow), next);
            self.targets.push((
                previous,
                Target::Adjust {
                    row,
                    forward: false,
                },
            ));
            self.targets
                .push((next, Target::Adjust { row, forward: true }));
            match field {
                Field::TabTitle => {
                    frame.render_widget(Line::styled("Mimux", Style::new().fg(MUTED)), source);
                }
                // The picker's choice of window has no source.
                Field::EditedWindow => {}
                _ if *chosen => {
                    frame.render_widget(Line::styled("custom ↺", Style::new().fg(ACCENT)), source);
                    self.targets.push((source, Target::Reset(row)));
                }
                _ => {
                    frame.render_widget(Line::styled("Ghostty", Style::new().fg(MUTED)), source);
                }
            }
        }
    }

    fn render_pet(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let Some(settings) = self.pet.settings.clone() else {
            let message = match &self.pet.failure {
                Some(failure) => failure.as_str(),
                None if self.pet.is_waiting_for_monitor => pet_control::MONITOR_WAKE_NOTICE,
                None => "Mimo is not running. Start him with mimux-pet show.",
            };
            frame.render_widget(Paragraph::new(message).wrap(Wrap { trim: true }), area);
            return;
        };
        let [intro, rows] =
            Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(area);
        frame.render_widget(
            Paragraph::new("Changes apply at once. Account visibility is in Usage.")
                .style(Style::new().fg(MUTED))
                .wrap(Wrap { trim: true }),
            intro,
        );
        for (row, area, selected) in self.visible_rows(frame, rows) {
            let Some(field) = super::pet::Field::ALL.get(row).copied() else {
                continue;
            };
            let label_width = if matches!(field, super::pet::Field::Look) {
                // Reserve the longest look name plus both arrows and their spacing.
                (area.width / 2).min(area.width.saturating_sub(16 + 7))
            } else {
                area.width / 2
            };
            let [label, previous, value, next] = Layout::horizontal([
                Constraint::Length(label_width),
                Constraint::Length(2),
                Constraint::Min(0),
                Constraint::Length(2),
            ])
            .spacing(1)
            .areas(area);
            frame.render_widget(
                Span::styled(
                    field.label(),
                    if selected {
                        Style::new().bold()
                    } else {
                        Style::new().fg(LABEL)
                    },
                ),
                label,
            );
            frame.render_widget(Span::raw(field.value(&settings)), value);
            if field.is_choice() {
                frame.render_widget(Span::styled("◀", Style::new().fg(ACCENT)), previous);
                frame.render_widget(Span::styled("▶", Style::new().fg(ACCENT)), next);
                self.targets.push((
                    previous,
                    Target::Adjust {
                        row,
                        forward: false,
                    },
                ));
                self.targets
                    .push((next, Target::Adjust { row, forward: true }));
            }
        }
    }

    fn render_ask(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let intro_line = match &self.ask.failure {
            Some(failure) => Line::styled(format!("● {failure}"), Style::new().fg(WARNING)),
            None => Line::styled(
                "The Ask window's next conversation starts Claude Code with this launcher. \
                 Changes save at once.",
                Style::new().fg(MUTED),
            ),
        };
        let [intro, rows] =
            Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(area);
        frame.render_widget(Paragraph::new(intro_line).wrap(Wrap { trim: true }), intro);
        for (row, area, selected) in self.visible_rows(frame, rows) {
            let [label, previous, value, next, status] = Layout::horizontal([
                Constraint::Length(ASK_LABEL_WIDTH),
                Constraint::Length(APPEARANCE_ARROW_WIDTH),
                Constraint::Length(APPEARANCE_VALUE_WIDTH_MAX),
                Constraint::Length(APPEARANCE_ARROW_WIDTH),
                Constraint::Min(0),
            ])
            .flex(Flex::Start)
            .spacing(1)
            .areas(area);
            frame.render_widget(
                Span::styled(
                    "Launcher",
                    if selected {
                        Style::new().bold()
                    } else {
                        Style::new().fg(LABEL)
                    },
                ),
                label,
            );
            let arrow = Style::new().fg(if selected { ACCENT } else { MUTED });
            frame.render_widget(Span::styled(" ◀", arrow), previous);
            frame.render_widget(
                Line::styled(
                    self.ask
                        .launcher
                        .as_ref()
                        .map_or("unreadable", |launcher| launcher.as_str())
                        .to_owned(),
                    Style::new().bold(),
                )
                .centered(),
                value,
            );
            frame.render_widget(Span::styled("▶ ", arrow), next);
            let (found, color) = if self.ask.is_found() {
                ("on PATH", SUCCESS)
            } else {
                ("not found", WARNING)
            };
            frame.render_widget(Span::styled(found, Style::new().fg(color)), status);
            self.targets.push((
                previous,
                Target::Adjust {
                    row,
                    forward: false,
                },
            ));
            self.targets
                .push((next, Target::Adjust { row, forward: true }));
        }
    }

    fn render_usage(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let rows = self.usage.rows();
        let intro_line = match self.usage.lost() {
            Some(reason) if !self.usage.has_snapshot() => Line::styled(
                format!("● Usage unavailable: {reason}"),
                Style::new().fg(WARNING),
            ),
            Some(reason) => Line::styled(
                format!("● {reason}; reconnecting"),
                Style::new().fg(WARNING),
            ),
            None if !self.usage.has_snapshot() => Line::styled(
                "Loading usage: waiting for the server's usage stream.",
                Style::new().fg(MUTED),
            ),
            None if !self.usage.has_accounts() => Line::styled(
                "No accounts tracked; Claude Code and Codex sessions report them here.",
                Style::new().fg(MUTED),
            ),
            None => Line::styled(
                "Choices save at once for Mimo's usage widget and the Agents sidebar.",
                Style::new().fg(MUTED),
            ),
        };
        let has_intro = area.height >= 6;
        let rows_height = u16::try_from(rows.len()).unwrap_or(u16::MAX);
        let [intro, _, rows_area] = Layout::vertical([
            Constraint::Length(u16::from(has_intro)),
            Constraint::Length(u16::from(has_intro)),
            Constraint::Max(rows_height),
        ])
        .areas(area);
        frame.render_widget(intro_line, intro);
        let name_width = rows
            .iter()
            .map(|row| text_width(usage_row_name(row)))
            .max()
            .unwrap_or_default();
        let fixed_width =
            name_width + 2 * APPEARANCE_ARROW_WIDTH + USAGE_CHOICE_WIDTH + USAGE_COLUMN_GAPS;
        let content_width = rows_area.width.saturating_sub(SELECTION_MARKER_WIDTH);
        let columns = UsageColumns {
            name: name_width,
            harness: if content_width >= fixed_width + USAGE_HARNESS_WIDTH {
                USAGE_HARNESS_WIDTH
            } else {
                0
            },
        };
        for (row, row_area, selected) in self.visible_rows(frame, rows_area) {
            if let Some(usage_row) = rows.get(row) {
                self.render_usage_row(frame, row_area, (row, usage_row), columns, selected);
            }
        }
    }

    fn render_usage_row(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        (row, usage_row): (usize, &UsageRow),
        columns: UsageColumns,
        selected: bool,
    ) {
        let (name, harness, rest) = if columns.harness > 0 {
            let [name, harness, rest] = Layout::horizontal([
                Constraint::Length(columns.name),
                Constraint::Length(columns.harness),
                Constraint::Min(0),
            ])
            .spacing(1)
            .areas(area);
            (name, harness, rest)
        } else {
            let [name, rest] =
                Layout::horizontal([Constraint::Length(columns.name), Constraint::Min(0)])
                    .spacing(1)
                    .areas(area);
            (name, Rect::default(), rest)
        };
        let [previous, choice, next, status] = Layout::horizontal([
            Constraint::Length(APPEARANCE_ARROW_WIDTH),
            Constraint::Length(USAGE_CHOICE_WIDTH),
            Constraint::Length(APPEARANCE_ARROW_WIDTH),
            Constraint::Min(0),
        ])
        .flex(Flex::Start)
        .spacing(1)
        .areas(rest);
        let name_style = if selected {
            Style::new().bold()
        } else {
            Style::new().fg(LABEL)
        };
        frame.render_widget(Span::styled(usage_row_name(usage_row), name_style), name);
        let (maker, choice_label) = match usage_row {
            UsageRow::AgentRows(agent_rows) => ("", agent_rows.label()),
            UsageRow::SubagentMark(mark) => ("", mark.label()),
            UsageRow::SidebarWindows(windows) => ("", windows.label()),
            UsageRow::Account(account) => {
                (account.harness.agent_name(), account.visibility.label())
            }
        };
        frame.render_widget(Span::styled(maker, secondary_text(selected)), harness);
        let arrow = Style::new().fg(if selected { ACCENT } else { MUTED });
        frame.render_widget(Span::styled(" ◀", arrow), previous);
        frame.render_widget(
            Line::styled(choice_label, Style::new().bold()).centered(),
            choice,
        );
        frame.render_widget(Span::styled("▶ ", arrow), next);
        self.targets.push((
            previous,
            Target::Adjust {
                row,
                forward: false,
            },
        ));
        self.targets
            .push((next, Target::Adjust { row, forward: true }));
        let status_line = match usage_row {
            UsageRow::AgentRows(agent_rows) => {
                Line::styled(agent_rows_detail(*agent_rows), secondary_text(selected))
            }
            UsageRow::SubagentMark(mark) => {
                Line::styled(subagent_mark_detail(*mark), secondary_text(selected))
            }
            UsageRow::SidebarWindows(windows) => {
                Line::styled(sidebar_windows_detail(*windows), secondary_text(selected))
            }
            UsageRow::Account(account) => {
                let (shown, color) = if account.is_shown() {
                    ("shown", SUCCESS)
                } else {
                    ("hidden", MUTED)
                };
                Line::from(vec![
                    Span::styled(shown, Style::new().fg(color)),
                    Span::styled(
                        format!(" · {}", account.sample.label()),
                        secondary_text(selected),
                    ),
                ])
            }
        };
        frame.render_widget(status_line, status);
    }

    fn render_shader_editor(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let previewing = self.desktop.as_ref().is_some_and(Connected::owns_preview);
        let [title, _, body, description] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(u16::from(area.height >= 16)),
            Constraint::Min(6),
            Constraint::Length(4),
        ])
        .areas(area);
        let [breadcrumb, badge] =
            Layout::horizontal([Constraint::Min(0), Constraint::Length(18)]).areas(title);
        frame.render_widget(
            Line::from(vec![
                Span::styled("Appearance", Style::new().fg(MUTED)),
                Span::styled("  ›  ", Style::new().fg(MUTED)),
                Span::styled("Shaders", Style::new().bold()),
                Span::styled(
                    format!("  for {}", self.edited_window.label()),
                    Style::new().fg(MUTED),
                ),
            ]),
            breadcrumb,
        );
        if previewing {
            frame.render_widget(
                Line::styled("● previewing", Style::new().fg(WARNING)).right_aligned(),
                badge,
            );
        }
        let [left, list] =
            Layout::horizontal([Constraint::Percentage(42), Constraint::Percentage(58)])
                .spacing(1)
                .areas(body);
        let role_count = self
            .shader_editor
            .as_ref()
            .map_or(0, |editing| editing.roles().len());
        let [stack, demo] = Layout::vertical([
            Constraint::Length(u16::try_from(role_count + 2).unwrap_or(u16::MAX)),
            Constraint::Min(3),
        ])
        .areas(left);
        self.render_shader_stack(frame, stack);
        self.render_cursor_demo(frame, demo);
        self.render_shader_list(frame, list);
        self.render_shader_description(frame, description);
    }

    fn render_shader_stack(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let Some(editing) = &self.shader_editor else {
            return;
        };
        let catalog = &self.choices.shaders;
        let block = panel().title(Line::styled(" Stack ", Style::new().fg(ACCENT).bold()));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let role_width = editing
            .roles()
            .iter()
            .map(|role| role.name().len())
            .max()
            .unwrap_or(0);
        let mut targets = Vec::new();
        for ((position, role), row) in editing.roles().iter().enumerate().zip(inner.rows()) {
            let names: Vec<&str> = catalog
                .role_shaders(*role)
                .filter(|index| editing.selection.contains(*index))
                .map(|index| catalog.shader(index).name.as_str())
                .collect();
            let focused = *role == editing.role();
            if focused {
                frame.buffer_mut().set_style(
                    row,
                    Style::new()
                        .bg(SELECTION_BACKGROUND)
                        .fg(SELECTION_FOREGROUND),
                );
            }
            let marker = if focused { "▍" } else { " " };
            let names = if names.is_empty() {
                Span::styled("-", Style::new().fg(MUTED))
            } else {
                Span::styled(names.join(", "), Style::new().fg(SHADER_ACTIVE))
            };
            frame.render_widget(
                Line::from(vec![
                    Span::styled(marker, Style::new().fg(ACCENT)),
                    Span::styled(
                        format!("{:role_width$}  ", role.name()),
                        Style::new().fg(SHADER_ROLE).bold(),
                    ),
                    names,
                ]),
                row,
            );
            targets.push((row, Target::ShaderRole(position)));
        }
        self.targets.extend(targets);
    }

    /// Places the terminal cursor on the preview's script so cursor shaders have motion to draw.
    fn render_cursor_demo(&self, frame: &mut Frame<'_>, area: Rect) {
        let block = panel().title(Line::styled(
            " Cursor preview ",
            Style::new().fg(ACCENT).bold(),
        ));
        let inner = block.inner(area).inner(Margin::new(1, 0));
        frame.render_widget(block, area);
        let Some(demo) = cursor_demo::frame(self.cursor_demo_tick, inner.width, inner.height)
        else {
            return;
        };
        let lines: Vec<Line<'_>> = demo
            .lines
            .iter()
            .map(|line| {
                Line::from(vec![
                    Span::styled(cursor_demo::PROMPT, Style::new().fg(ACCENT)),
                    Span::raw(line.as_str()),
                ])
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), inner);
        frame.set_cursor_position(Position::new(
            inner.x + demo.cursor_column,
            inner.y + demo.cursor_row,
        ));
    }

    fn render_shader_list(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let Some(editing) = &self.shader_editor else {
            return;
        };
        let catalog = &self.choices.shaders;
        let role = editing.role();
        let mut title = vec![Span::styled(
            format!(" {} ", role.name()),
            Style::new().fg(ACCENT).bold(),
        )];
        if role.is_exclusive() {
            title.push(Span::styled(
                " live preview ",
                Style::new().bg(LIVE_PREVIEW_BADGE).fg(ON_ACCENT).bold(),
            ));
            title.push(Span::raw(" "));
        }
        let block = panel().title(Line::from(title));
        let inner = block.inner(area).inner(Margin::new(1, 0));
        frame.render_widget(block, area);
        let (selected_marker, unselected_marker) = if role.is_exclusive() {
            ("(•)", "( )")
        } else {
            ("[x]", "[ ]")
        };
        let rows = editing.rows(catalog);
        let highlighted = editing.row_position();
        let offset = scroll_offset(
            self.shader_rows_offset,
            highlighted,
            usize::from(inner.height),
            rows.len(),
        );
        let mut targets = Vec::new();
        for ((position, row), line_area) in rows.iter().enumerate().skip(offset).zip(inner.rows()) {
            let marker = if editing.is_selected(catalog, *row) {
                Span::styled(selected_marker, Style::new().fg(SHADER_ACTIVE))
            } else {
                Span::styled(unselected_marker, Style::new().fg(MUTED))
            };
            let name = match row {
                ShaderRow::None => "none",
                ShaderRow::Shader(index) => catalog.shader(*index).name.as_str(),
            };
            let line = Line::from(vec![marker, Span::raw(" "), Span::raw(name)]);
            let line = if position == highlighted {
                line.style(Style::new().bg(ACCENT).fg(ON_ACCENT).bold())
            } else {
                line
            };
            frame.render_widget(line, line_area);
            targets.push((line_area, Target::ShaderRow(position)));
        }
        self.shader_rows_offset = offset;
        self.targets.extend(targets);
    }

    fn render_shader_description(&self, frame: &mut Frame<'_>, area: Rect) {
        let Some(editing) = &self.shader_editor else {
            return;
        };
        let catalog = &self.choices.shaders;
        let description = match editing.highlighted(catalog) {
            ShaderRow::None => format!("Turns the {} role off.", editing.role().name()),
            ShaderRow::Shader(index) => catalog.shader(index).description.clone(),
        };
        frame.render_widget(
            Paragraph::new(description)
                .style(Style::new().fg(LABEL))
                .wrap(Wrap { trim: true })
                .block(panel().padding(Padding::horizontal(1))),
            area,
        );
    }

    fn render_disconnected(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let panel = area.centered(Constraint::Max(56), Constraint::Max(9));
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(MUTED));
        let inner = block.inner(panel);
        frame.render_widget(block, panel);
        let [_, title, _, button_row, _, detail] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .areas(inner);
        frame.render_widget(
            Line::styled("mimux-gui is not running.", Style::new().bold()).centered(),
            title,
        );
        let (label, style) = if self.starting_desktop {
            (
                format!("  {} Starting the desktop  ", self.spinner()),
                Style::new().fg(WARNING),
            )
        } else {
            let keys = self
                .keycap_text(PickerCommand::OpenDesktop)
                .map_or_else(String::new, |keys| format!("  {keys}"));
            (
                format!("  Open desktop{keys}  "),
                Style::new().bg(ACCENT).fg(ON_ACCENT).bold(),
            )
        };
        let button = button_row.centered_horizontally(Constraint::Length(text_width(&label)));
        frame.render_widget(Span::styled(label, style), button);
        if !self.starting_desktop {
            self.targets
                .push((button, Target::Command(PickerCommand::OpenDesktop)));
        }
        frame.render_widget(
            Paragraph::new("Sessions and settings appear here once the desktop answers.")
                .style(Style::new().fg(MUTED))
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: true }),
            detail,
        );
    }

    /// Dims the picker behind a dialog that alone takes clicks.
    fn render_kill_confirmation(&mut self, frame: &mut Frame<'_>) {
        let (Some(entry), Some(_)) = (&self.kill_pending, &self.desktop) else {
            return;
        };
        let color = terminal_color(&entry.color).unwrap_or(ACCENT);
        let session = super::session_label(entry);
        let project = entry.project_name.clone();
        dim(frame.buffer_mut());
        self.targets.clear();
        let area = frame.area().centered(
            Constraint::Max(CONFIRMATION_WIDTH_MAX),
            Constraint::Length(CONFIRMATION_HEIGHT),
        );
        frame.render_widget(Clear, area);
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(DANGER))
            .title(Line::styled(
                " Kill session ",
                Style::new().fg(DANGER).bold(),
            ))
            .padding(Padding::horizontal(2));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let [_, name, _, explanation, _, buttons] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(2),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(inner);
        frame.render_widget(
            Line::from(vec![
                Span::styled("▍ ", Style::new().fg(color)),
                Span::styled(session, Style::new().bold()),
                Span::styled(format!("  {project}"), Style::new().fg(MUTED)),
            ]),
            name,
        );
        frame.render_widget(
            Paragraph::new(
                "Ends the session and every process in it. Its tabs close on every device.",
            )
            .style(Style::new().fg(LABEL))
            .wrap(Wrap { trim: true }),
            explanation,
        );
        let cancel = self
            .keycap_text(PickerCommand::Cancel)
            .map_or_else(|| " Cancel ".to_owned(), |keys| format!(" {keys}  Cancel "));
        let confirm = self
            .keycap_text(PickerCommand::Confirm)
            .map_or_else(|| " Kill ".to_owned(), |keys| format!(" {keys}  Kill "));
        let [cancel_area, confirm_area] = Layout::horizontal([
            Constraint::Length(text_width(&cancel)),
            Constraint::Length(text_width(&confirm)),
        ])
        .spacing(2)
        .flex(Flex::End)
        .areas(buttons);
        frame.render_widget(
            Span::styled(
                cancel,
                Style::new().bg(KEYCAP_BACKGROUND).fg(KEYCAP_FOREGROUND),
            ),
            cancel_area,
        );
        frame.render_widget(
            Span::styled(confirm, Style::new().bg(DANGER_BUTTON).fg(ON_ACCENT).bold()),
            confirm_area,
        );
        self.targets
            .push((cancel_area, Target::Command(PickerCommand::Cancel)));
        self.targets
            .push((confirm_area, Target::Command(PickerCommand::Confirm)));
    }

    fn status_line(&self) -> Line<'static> {
        match &self.notice {
            Some(Notice::Failure(message)) => {
                Line::styled(format!("✗ {message}"), Style::new().fg(DANGER))
            }
            Some(Notice::Success(message)) => {
                Line::styled(format!("✓ {message}"), Style::new().fg(SUCCESS))
            }
            Some(Notice::Hint(message)) => {
                Line::styled(format!("› {message}"), Style::new().fg(WARNING))
            }
            None if self.starting_desktop => Line::styled(
                format!("{} Waiting for the desktop to answer", self.spinner()),
                Style::new().fg(WARNING),
            ),
            None => self.desktop.as_ref().map_or_else(Line::default, |desktop| {
                if let Some(offline) = self.selected_offline_host() {
                    return Line::styled(
                        format!("{} is unreachable: {}", offline.host, offline.reason),
                        Style::new().fg(WARNING),
                    );
                }
                let color = if desktop.state.connected {
                    MUTED
                } else {
                    WARNING
                };
                Line::styled(desktop.state.message.clone(), Style::new().fg(color))
            }),
        }
    }

    fn selected_offline_host(&self) -> Option<&mimux_wire::ghostty::OfflineHost> {
        if self.section != Section::Sessions {
            return None;
        }
        let entry = self.selected_session()?;
        super::offline_host(&self.desktop.as_ref()?.state, entry)
    }

    fn chips(&self) -> Vec<Chip> {
        let chip = |command: PickerCommand, label: &str| {
            self.keycap_text(command).map(|keys| Chip {
                keys,
                label: label.to_owned(),
                command: Some(command),
            })
        };
        let pair = |first: PickerCommand, second: PickerCommand, label: &str| {
            Some(Chip {
                keys: join_keycaps(&self.keycap_text(first)?, &self.keycap_text(second)?),
                label: label.to_owned(),
                command: None,
            })
        };
        let dismiss = if self.query.is_empty() {
            "Quit"
        } else {
            "Clear"
        };
        let chips = match self.screen() {
            super::Screen::Disconnected => vec![
                chip(PickerCommand::OpenDesktop, "Open desktop"),
                chip(PickerCommand::Refresh, "Retry"),
                chip(PickerCommand::Cancel, dismiss),
            ],
            super::Screen::ConfirmKill => Vec::new(),
            super::Screen::Shaders => vec![
                pair(PickerCommand::Up, PickerCommand::Down, "Move"),
                pair(PickerCommand::Left, PickerCommand::Right, "Role"),
                chip(PickerCommand::Toggle, "Select"),
                chip(PickerCommand::Save, "Save"),
                chip(PickerCommand::Activate, "Done"),
                chip(PickerCommand::Cancel, "Back"),
            ],
            super::Screen::Tabs => vec![
                pair(PickerCommand::Left, PickerCommand::Right, "Switch section"),
                chip(PickerCommand::Down, "Enter"),
                chip(PickerCommand::Cancel, dismiss),
            ],
            super::Screen::Sessions => vec![
                chip(
                    PickerCommand::Activate,
                    if self
                        .selected_session()
                        .is_some_and(|entry| !entry.in_profile)
                    {
                        "Add & open"
                    } else {
                        "Open"
                    },
                ),
                self.selected_session_match()
                    .filter(|matched| cycles_offer_hosts(matched))
                    .and_then(|_| pair(PickerCommand::Left, PickerCommand::Right, "Host")),
                chip(PickerCommand::KillSession, "Kill"),
                chip(PickerCommand::CloseSession, "Close tab"),
                pair(PickerCommand::Up, PickerCommand::Down, "Move"),
                chip(PickerCommand::NextSection, "Next section"),
                chip(PickerCommand::Cancel, dismiss),
            ],
            super::Screen::Profiles => vec![
                chip(PickerCommand::Activate, "Projects"),
                chip(PickerCommand::Toggle, "Use profile"),
                pair(PickerCommand::Up, PickerCommand::Down, "Move"),
                chip(PickerCommand::NextSection, "Next section"),
                chip(PickerCommand::Cancel, dismiss),
            ],
            super::Screen::ProfileProjects => {
                let (toggle, dismiss) = self.profile_projects_labels();
                vec![
                    chip(PickerCommand::Activate, toggle),
                    pair(PickerCommand::MoveUp, PickerCommand::MoveDown, "Reorder"),
                    pair(PickerCommand::Up, PickerCommand::Down, "Select"),
                    chip(PickerCommand::Save, "Save"),
                    chip(PickerCommand::Cancel, dismiss),
                ]
            }
            super::Screen::Pet => vec![
                pair(PickerCommand::Left, PickerCommand::Right, "Change"),
                chip(PickerCommand::Activate, "Apply"),
                chip(PickerCommand::Cancel, dismiss),
            ],
            super::Screen::Usage | super::Screen::Ask => vec![
                pair(PickerCommand::Left, PickerCommand::Right, "Change"),
                chip(PickerCommand::NextSection, "Next section"),
                chip(PickerCommand::Cancel, dismiss),
            ],
            super::Screen::Appearance => vec![
                pair(PickerCommand::Left, PickerCommand::Right, "Adjust"),
                chip(PickerCommand::Reset, "Reset"),
                chip(PickerCommand::Save, "Save"),
                chip(PickerCommand::Revert, "Revert"),
                chip(PickerCommand::NextSection, "Next section"),
                chip(PickerCommand::Cancel, dismiss),
            ],
        };
        chips.into_iter().flatten().collect()
    }

    /// What the project editor's Enter and Esc do to the highlighted project and the draft.
    fn profile_projects_labels(&self) -> (&'static str, &'static str) {
        let editor = self.projects_editor.as_ref();
        let toggle = match editor
            .and_then(ProfileProjectsEditor::selected_entry)
            .map(|entry| entry.membership)
        {
            Some(Membership::InProfile) => "Remove",
            Some(Membership::Available) | None => "Add",
        };
        let dismiss = match editor {
            Some(editor) if !editor.filter().is_empty() => "Clear",
            Some(editor) if editor.dirty() => "Discard",
            _ => "Back",
        };
        (toggle, dismiss)
    }

    fn render_footer(&mut self, frame: &mut Frame<'_>, area: Rect, rows: Vec<Vec<(u16, Chip)>>) {
        for (chips, row) in rows.into_iter().zip(area.rows()) {
            self.render_footer_row(frame, row, &chips);
        }
    }

    fn render_footer_row(&mut self, frame: &mut Frame<'_>, row: Rect, chips: &[(u16, Chip)]) {
        let mut spans = Vec::new();
        for (index, (x, chip)) in chips.iter().enumerate() {
            if index > 0 {
                spans.push(Span::raw(CHIP_GAP));
            }
            spans.extend(chip.spans());
            let area = Rect::new(row.x.saturating_add(*x), row.y, chip.width(), 1);
            self.targets.extend(
                chip.command
                    .map(|command| (area.intersection(row), Target::Command(command))),
            );
        }
        frame.render_widget(Line::from(spans), row);
    }
}

/// Joins two keycaps, writing a modifier both share once: `↑↓`, `Shift+↑↓`, or `Del/x`.
fn join_keycaps(first: &str, second: &str) -> String {
    let single = |key: &str| key.chars().count() == 1;
    match (first.rsplit_once('+'), second.rsplit_once('+')) {
        (Some((modifiers, first_key)), Some((other_modifiers, second_key)))
            if modifiers == other_modifiers && single(first_key) && single(second_key) =>
        {
            format!("{modifiers}+{first_key}{second_key}")
        }
        _ if single(first) && single(second) => format!("{first}{second}"),
        _ => format!("{first}/{second}"),
    }
}

/// Places chips left to right, wrapping onto at most `FOOTER_ROWS_MAX` rows and dropping the
/// remainder.
fn wrap_chips(chips: Vec<Chip>, width: u16) -> Vec<Vec<(u16, Chip)>> {
    let gap = text_width(CHIP_GAP);
    let mut rows: Vec<Vec<(u16, Chip)>> = vec![Vec::new()];
    let mut x = 0;
    for chip in chips {
        let mut start = if x == 0 { 0 } else { x + gap };
        if x > 0 && start + chip.width() > width {
            if rows.len() == FOOTER_ROWS_MAX {
                break;
            }
            rows.push(Vec::new());
            start = 0;
        }
        x = start + chip.width();
        if let Some(row) = rows.last_mut() {
            row.push((start, chip));
        }
    }
    rows
}

/// Draws a scrollbar when `count` rows overflow `area`, returning the area left for the rows.
fn render_scrollbar(frame: &mut Frame<'_>, area: Rect, count: usize, offset: usize) -> Rect {
    let visible = usize::from(area.height);
    if count <= visible {
        return area;
    }
    let positions = count - visible + 1;
    let mut state = ScrollbarState::new(positions)
        .position(offset)
        .viewport_content_length(visible);
    frame.render_stateful_widget(
        Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(Some("│"))
            .track_style(Style::new().fg(MUTED))
            .thumb_symbol("┃")
            .thumb_style(Style::new().fg(ACCENT)),
        area,
        &mut state,
    );
    Rect {
        width: area.width.saturating_sub(2),
        ..area
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProjectLine {
    Heading(Membership),
    Empty(Membership),
    /// Indexes the editor's entries.
    Entry(usize),
}

/// Lists profile members, then available projects, each under a heading or with an empty note.
fn project_lines(entries: &[ProjectEntry]) -> Vec<ProjectLine> {
    let mut lines = Vec::with_capacity(entries.len() + 4);
    for membership in [Membership::InProfile, Membership::Available] {
        lines.push(ProjectLine::Heading(membership));
        let start = lines.len();
        lines.extend(
            entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.membership == membership)
                .map(|(row, _)| ProjectLine::Entry(row)),
        );
        if lines.len() == start {
            lines.push(ProjectLine::Empty(membership));
        }
    }
    lines
}

fn render_project_note(frame: &mut Frame<'_>, area: Rect, line: ProjectLine) {
    match line {
        ProjectLine::Heading(membership) => {
            let label = match membership {
                Membership::InProfile => "In profile",
                Membership::Available => "Available",
            };
            frame.render_widget(Span::styled(label, Style::new().fg(LABEL).bold()), area);
        }
        ProjectLine::Empty(membership) => {
            let message = match membership {
                Membership::InProfile => "No projects in this profile.",
                Membership::Available => "No more projects are available.",
            };
            frame.render_widget(
                Span::styled(message, Style::new().fg(MUTED)),
                area.inner(Margin::new(SELECTION_MARKER_WIDTH, 0)),
            );
        }
        ProjectLine::Entry(_) => {}
    }
}

fn render_profile_projects_title(
    frame: &mut Frame<'_>,
    area: Rect,
    editor: &ProfileProjectsEditor,
) {
    let profile = editor.profile();
    let [red, green, blue] = profile.appearance().color().rgb().components();
    let mut status = vec![Span::styled(
        format!("{}/{PROFILE_PROJECTS_MAX}", editor.member_count()),
        Style::new().fg(MUTED),
    )];
    if editor.dirty() {
        status.push(Span::styled("  ● unsaved", Style::new().fg(WARNING)));
    }
    let status = Line::from(status);
    let [breadcrumb, badge] = Layout::horizontal([
        Constraint::Min(0),
        Constraint::Length(u16::try_from(status.width()).unwrap_or(u16::MAX)),
    ])
    .areas(area);
    frame.render_widget(
        Line::from(vec![
            Span::styled("Profiles", Style::new().fg(MUTED)),
            Span::styled("  ›  ", Style::new().fg(MUTED)),
            Span::styled("◆ ", Style::new().fg(Color::Rgb(red, green, blue))),
            Span::styled(profile.name().to_string(), Style::new().bold()),
            Span::styled("  ›  ", Style::new().fg(MUTED)),
            Span::styled("Projects", Style::new().bold()),
        ]),
        breadcrumb,
    );
    frame.render_widget(status.right_aligned(), badge);
}

/// Keeps the selected row visible while moving the window as little as possible.
fn scroll_offset(previous: usize, selected: usize, visible: usize, count: usize) -> usize {
    if visible == 0 {
        return 0;
    }
    let offset = previous.min(count.saturating_sub(visible));
    if selected < offset {
        selected
    } else if selected >= offset + visible {
        selected + 1 - visible
    } else {
        offset
    }
}

fn highlight(text: &str, positions: &[usize], base: Style) -> Vec<Span<'static>> {
    let emphasized = base.fg(ACCENT).bold();
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut run = String::new();
    let mut run_matched = false;
    for (index, character) in text.chars().enumerate() {
        let matched = positions.contains(&index);
        if matched != run_matched && !run.is_empty() {
            let style = if run_matched { emphasized } else { base };
            spans.push(Span::styled(std::mem::take(&mut run), style));
        }
        run_matched = matched;
        run.push(character);
    }
    if !run.is_empty() {
        spans.push(Span::styled(
            run,
            if run_matched { emphasized } else { base },
        ));
    }
    spans
}

fn secondary_text(selected: bool) -> Style {
    Style::new().fg(if selected { SELECTION_MUTED } else { MUTED })
}

fn keycap(keys: &str) -> Span<'static> {
    Span::styled(
        format!(" {keys} "),
        Style::new().bg(KEYCAP_BACKGROUND).fg(KEYCAP_FOREGROUND),
    )
}

/// Parses a catalog `#rrggbb` color; an empty or malformed one draws none.
fn terminal_color(color: &str) -> Option<Color> {
    let [red, green, blue] = RgbColor::try_new(color).ok()?.components();
    Some(Color::Rgb(red, green, blue))
}

fn dim(buffer: &mut Buffer) {
    for cell in &mut buffer.content {
        cell.set_fg(MUTED).set_bg(Color::Reset);
        cell.modifier = Modifier::empty();
    }
}

/// Each row's value and whether the draft sets it, for `edited_window`.
fn appearance_values(desktop: &Connected, edited_window: DesktopWindow) -> Vec<(String, bool)> {
    let inherited = &desktop.state.inherited;
    let draft = desktop.draft.get(edited_window);
    Field::ALL
        .into_iter()
        .map(|field| match field {
            Field::Font => (
                draft
                    .font
                    .as_ref()
                    .or(inherited.font.as_ref())
                    .map_or_else(|| "Ghostty default".to_owned(), ToString::to_string),
                draft.font.is_some(),
            ),
            Field::FontSize => (
                format!(
                    "{} pt",
                    draft
                        .font_size
                        .as_ref()
                        .map_or(inherited.font_size_points, |size| *size.as_ref())
                ),
                draft.font_size.is_some(),
            ),
            Field::Theme => (
                draft
                    .theme
                    .as_ref()
                    .or(inherited.theme.as_ref())
                    .map_or_else(|| "None".to_owned(), ToString::to_string),
                draft.theme.is_some(),
            ),
            Field::Padding => (
                format!(
                    "{} pt",
                    draft
                        .padding
                        .as_ref()
                        .map_or(inherited.padding_points, |padding| *padding.as_ref())
                ),
                draft.padding.is_some(),
            ),
            Field::Opacity => (
                format!(
                    "{}%",
                    draft
                        .opacity
                        .as_ref()
                        .map_or(inherited.opacity_percent, |opacity| *opacity.as_ref())
                ),
                draft.opacity.is_some(),
            ),
            Field::EditedWindow => (edited_window.label().to_owned(), false),
            Field::Shader => {
                let paths: Vec<_> = match &draft.shaders {
                    Some(stack) => stack.paths().iter().collect(),
                    None => inherited
                        .shaders
                        .iter()
                        .map(|shader| &shader.path)
                        .collect(),
                };
                (
                    stack_label(
                        &paths
                            .into_iter()
                            .filter_map(|path| path.as_ref().file_stem())
                            .map(|name| name.to_string_lossy().into_owned())
                            .collect::<Vec<_>>(),
                    ),
                    draft.shaders.is_some(),
                )
            }
            Field::Animation => (
                match draft.animate.unwrap_or(inherited.animate) {
                    CustomShaderAnimation::Focused => "While focused",
                    CustomShaderAnimation::Always => "Always",
                    CustomShaderAnimation::Disabled => "Off",
                }
                .to_owned(),
                draft.animate.is_some(),
            ),
            Field::ShaderFps => (
                match draft.shader_fps.unwrap_or(inherited.shader_fps) {
                    ShaderFrameRate::Target(target) => format!("{target} fps or more"),
                    ShaderFrameRate::Uncapped => "Uncapped".to_owned(),
                },
                draft.shader_fps.is_some(),
            ),
            Field::TabTitle => (
                match desktop.state.tab_title_mode {
                    TerminalTabTitleMode::Name => "Session",
                    TerminalTabTitleMode::Terminal => "Terminal",
                    TerminalTabTitleMode::NameAndTerminal => "Session | terminal",
                }
                .to_owned(),
                false,
            ),
        })
        .collect()
}

fn stack_label(names: &[String]) -> String {
    match names {
        [] => "Off".to_owned(),
        [only] => only.clone(),
        [first, rest @ ..] => format!("{first} +{}", rest.len()),
    }
}

fn usage_row_name(row: &UsageRow) -> &str {
    match row {
        UsageRow::AgentRows(_) => "Agent rows",
        UsageRow::SubagentMark(_) => "Subagents",
        UsageRow::SidebarWindows(_) => "Sidebar usage",
        UsageRow::Account(account) => account.name.as_ref(),
    }
}

/// What each agent's row in the Agents sidebar shows under `agent_rows`.
const fn agent_rows_detail(agent_rows: SidebarAgentRows) -> &'static str {
    match agent_rows {
        SidebarAgentRows::Detailed => "step, task, context, and how it ended",
        SidebarAgentRows::Compact => "calm rows without details",
    }
}

/// How each agent's row in the Agents sidebar marks its running subagents under `mark`.
const fn subagent_mark_detail(mark: SidebarSubagentMark) -> &'static str {
    match mark {
        SidebarSubagentMark::Orbit => "sparks circle the project icon",
        SidebarSubagentMark::Trail => "sparks follow the session's name",
    }
}

/// What the Agents sidebar's usage line shows for each account under `windows`.
const fn sidebar_windows_detail(windows: SidebarUsageWindows) -> &'static str {
    match windows {
        SidebarUsageWindows::Fuller => "5h or week, whichever is fuller",
        SidebarUsageWindows::WeekWithFiveHour => "the week, with the 5h share faint",
    }
}

/// How wide a usage row's name and maker columns are; the maker's is empty when it does not fit.
#[derive(Clone, Copy)]
struct UsageColumns {
    name: u16,
    harness: u16,
}

fn panel() -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(MUTED))
}

fn render_empty(frame: &mut Frame<'_>, area: Rect, title: &str, detail: &str) {
    let [title_area, detail_area] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(1)])
            .areas(area.centered_vertically(Constraint::Length(2)));
    frame.render_widget(
        Line::styled(title.to_owned(), Style::new().fg(LABEL).bold()).centered(),
        title_area,
    );
    frame.render_widget(
        Line::styled(detail.to_owned(), Style::new().fg(MUTED)).centered(),
        detail_area,
    );
}

fn text_width(text: &str) -> u16 {
    u16::try_from(Span::raw(text).width()).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_keeps_the_selection_visible_with_minimal_movement() {
        assert_eq!(scroll_offset(0, 2, 5, 10), 0);
        assert_eq!(scroll_offset(0, 7, 5, 10), 3);
        assert_eq!(scroll_offset(3, 4, 5, 10), 3);
        assert_eq!(scroll_offset(3, 1, 5, 10), 1);
        assert_eq!(scroll_offset(8, 6, 5, 7), 2);
        assert_eq!(scroll_offset(4, 0, 0, 10), 0);
    }

    #[test]
    fn chips_wrap_onto_two_rows_and_drop_the_rest() {
        let chip = |label: &str| Chip {
            keys: "q".to_owned(),
            label: label.to_owned(),
            command: None,
        };
        let rows = wrap_chips(
            vec![chip("aaaa"), chip("bbbb"), chip("cccc"), chip("dddd")],
            16,
        );

        let positions: Vec<Vec<(u16, &str)>> = rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|(x, chip)| (*x, chip.label.as_str()))
                    .collect()
            })
            .collect();
        assert_eq!(positions, vec![vec![(0, "aaaa")], vec![(0, "bbbb")]]);
        let rows = wrap_chips(vec![chip("a"), chip("b")], 40);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][1].0, 7);
    }

    #[test]
    fn paired_keycaps_share_their_modifiers() {
        assert_eq!(join_keycaps("↑", "↓"), "↑↓");
        assert_eq!(join_keycaps("Shift+↑", "Shift+↓"), "Shift+↑↓");
        assert_eq!(join_keycaps("Ctrl+↑", "Shift+↓"), "Ctrl+↑/Shift+↓");
        assert_eq!(join_keycaps("Ctrl++", "Ctrl+-"), "Ctrl++/Ctrl+-");
        assert_eq!(join_keycaps("Home", "End"), "Home/End");
    }

    #[test]
    fn highlights_split_text_into_matched_and_plain_runs() {
        let spans = highlight("gtl-1", &[0, 1, 4], Style::new());
        let texts: Vec<&str> = spans.iter().map(|span| span.content.as_ref()).collect();
        assert_eq!(texts, ["gt", "l-", "1"]);
        assert_eq!(spans[0].style.fg, Some(ACCENT));
        assert_eq!(spans[1].style.fg, None);
    }
}
