//! A drag on the tab row, without a toolkit: which tabs move, where each heads, and what the drop
//! asks for.
//!
//! A press on a tab of a project starts a drag once the pointer passes the drag threshold. In
//! [`DragMode::Tab`] the tab follows the pointer within its project's run and its siblings make
//! room; once the pointer passes the run's edge, [`DragMode::Rail`] moves the whole run among the
//! other runs until release. A run of one tab starts in rail mode. Tabs without a project, such
//! as the Settings tab, never move: a press on one starts no drag, and runs move only among runs.
//!
//! A tab or run lands where its middle passes the middles of the others, as they stood when the
//! drag began. Tabs ease toward where the drag puts them with a [`Slide`], and from where they
//! drew as the drag ended into their places, as [`SettleFrom`] says.

use mimux_application::ghostty::move_desktop_tabs::MoveDesktopTabs;
use mimux_gui::window_shell::row::{ProjectRun, TabRowKey};
use mimux_models::{HostSession, ProjectBeside, ProjectId};

use crate::motion::{FrameTime, OPEN_DURATION, ease_out_cubic};

/// One tab of the row as the drag found it, in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct DragSpan {
    /// Where the tab starts, in strip pixels.
    pub(super) start_px: f64,
    /// Where the next tab starts, past this tab's gap.
    pub(super) end_px: f64,
    pub(super) run: ProjectRun,
    /// The tab belongs to a project, so it and its run can move.
    pub(super) movable: bool,
}

impl DragSpan {
    fn middle_px(self) -> f64 {
        f64::midpoint(self.start_px, self.end_px)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DragMode {
    /// Pressed, short of the drag threshold; letting go stays a click.
    Pressed,
    /// The tab moves within its project's run.
    Tab,
    /// The tab's run moves among the other runs, until release.
    Rail,
}

/// What a drop asks for, by the tabs' indexes when the drag began.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum TabDrop {
    /// The dragged tab's run, in its new order.
    Tabs(Vec<usize>),
    /// The dragged run moved right after the run of the tab named, or right before it when the
    /// run now leads.
    RunAfter(usize),
    RunBefore(usize),
}

impl TabDrop {
    /// The desktop's move for this drop of tab `dragged`, by the row's `keys` and their
    /// `projects` as the drag began; none when a tab it names has no session or project, or a run
    /// lands beside its own project.
    pub(super) fn desktop_move(
        &self,
        keys: &[TabRowKey],
        projects: &[Option<ProjectId>],
        dragged: usize,
    ) -> Option<MoveDesktopTabs> {
        let project = |tab: usize| projects.get(tab)?.clone();
        let moved = project(dragged)?;
        match self {
            Self::Tabs(order) => {
                let sessions: Option<Vec<HostSession>> = order
                    .iter()
                    .map(|tab| match keys.get(*tab)? {
                        TabRowKey::Session(session) => Some(session.clone()),
                        TabRowKey::LocalShell(_) | TabRowKey::Settings => None,
                    })
                    .collect();
                Some(MoveDesktopTabs::Tabs {
                    project: moved,
                    sessions: sessions?,
                })
            }
            Self::RunAfter(tab) | Self::RunBefore(tab) => {
                let neighbor = project(*tab).filter(|neighbor| *neighbor != moved)?;
                let beside = match self {
                    Self::RunBefore(_) => ProjectBeside::Before(neighbor),
                    Self::RunAfter(_) | Self::Tabs(_) => ProjectBeside::After(neighbor),
                };
                Some(MoveDesktopTabs::Project {
                    project: moved,
                    beside,
                })
            }
        }
    }
}

/// How far each tab stands from where the drag began, in two parts: its run's shift, which its
/// run's underline follows, and its own within the run.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct DragShifts {
    pub(super) run_px: Vec<f64>,
    pub(super) tab_px: Vec<f64>,
}

/// A run of one project's tabs, or a tab without a project, by its first and last tabs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RowUnit {
    first: usize,
    last: usize,
    movable: bool,
}

#[derive(Debug)]
pub(super) struct TabDrag {
    spans: Vec<DragSpan>,
    units: Vec<RowUnit>,
    tab: usize,
    /// The dragged tab's unit.
    unit: usize,
    press_px: f64,
    pointer_px: f64,
    mode: DragMode,
}

impl TabDrag {
    /// A press at `pointer_px` on tab `tab` of the row `spans` describes; none for a tab that
    /// cannot move.
    pub(super) fn press(spans: Vec<DragSpan>, tab: usize, pointer_px: f64) -> Option<Self> {
        if !spans.get(tab)?.movable {
            return None;
        }
        let units = units(&spans);
        let unit = units
            .iter()
            .position(|unit| (unit.first..=unit.last).contains(&tab))?;
        Some(Self {
            spans,
            units,
            tab,
            unit,
            press_px: pointer_px,
            pointer_px,
            mode: DragMode::Pressed,
        })
    }

    pub(super) const fn mode(&self) -> DragMode {
        self.mode
    }

    pub(super) const fn tab(&self) -> usize {
        self.tab
    }

    /// The dragged tab's run, by its first and last tabs.
    pub(super) fn run(&self) -> (usize, usize) {
        let unit = self.units[self.unit];
        (unit.first, unit.last)
    }

    /// Follows the pointer to `pointer_px`, returning whether the mode changed: past
    /// `threshold_px` from the press the drag starts, and past its run's edge a tab's drag moves
    /// the run.
    pub(super) fn point(&mut self, pointer_px: f64, threshold_px: f64) -> bool {
        self.pointer_px = pointer_px;
        let unit = self.units[self.unit];
        let mut next = self.mode;
        if next == DragMode::Pressed && (pointer_px - self.press_px).abs() >= threshold_px {
            next = if unit.first == unit.last {
                DragMode::Rail
            } else {
                DragMode::Tab
            };
        }
        if next == DragMode::Tab
            && (pointer_px < self.spans[unit.first].start_px
                || pointer_px > self.spans[unit.last].end_px)
        {
            next = DragMode::Rail;
        }
        let changed = next != self.mode;
        self.mode = next;
        changed
    }

    /// How far the pointer moved since the press.
    fn moved_px(&self) -> f64 {
        self.pointer_px - self.press_px
    }

    /// The row's tabs in the order the drag shows them.
    pub(super) fn order(&self) -> Vec<usize> {
        match self.mode {
            DragMode::Pressed => (0..self.spans.len()).collect(),
            DragMode::Tab => {
                let (first, last) = self.run();
                let run = self.tab_order();
                (0..first)
                    .chain(run)
                    .chain(last + 1..self.spans.len())
                    .collect()
            }
            DragMode::Rail => self
                .unit_order()
                .into_iter()
                .flat_map(|unit| self.units[unit].first..=self.units[unit].last)
                .collect(),
        }
    }

    /// The dragged run's tabs, with the dragged tab where its middle passed its siblings'.
    fn tab_order(&self) -> Vec<usize> {
        let (first, last) = self.run();
        let middle = self.spans[self.tab].middle_px() + self.moved_px();
        let mut run: Vec<usize> = (first..=last).filter(|tab| *tab != self.tab).collect();
        let index = run
            .iter()
            .filter(|tab| self.spans[**tab].middle_px() < middle)
            .count();
        run.insert(index, self.tab);
        run
    }

    /// The units in the order the drag shows them: the runs, the dragged one where its middle
    /// passed the others', take the places of runs, and tabs without a project keep theirs.
    fn unit_order(&self) -> Vec<usize> {
        let middle = |unit: usize| {
            let unit = self.units[unit];
            f64::midpoint(
                self.spans[unit.first].start_px,
                self.spans[unit.last].end_px,
            )
        };
        let dragged = middle(self.unit) + self.moved_px();
        let mut runs: Vec<usize> = (0..self.units.len())
            .filter(|unit| *unit != self.unit && self.units[*unit].movable)
            .collect();
        let index = runs.iter().filter(|unit| middle(**unit) < dragged).count();
        runs.insert(index, self.unit);
        let mut runs = runs.into_iter();
        (0..self.units.len())
            .filter_map(|unit| {
                if self.units[unit].movable {
                    runs.next()
                } else {
                    Some(unit)
                }
            })
            .collect()
    }

    /// How far each tab stands from where it began: the dragged tab or run follows the pointer
    /// within its run or the row, and the others take their places in the shown order.
    pub(super) fn shifts(&self) -> DragShifts {
        let mut shifts = DragShifts {
            run_px: vec![0.0; self.spans.len()],
            tab_px: vec![0.0; self.spans.len()],
        };
        match self.mode {
            DragMode::Pressed => {}
            DragMode::Tab => {
                let (first, last) = self.run();
                for (slot, tab) in (first..=last).zip(self.tab_order()) {
                    shifts.tab_px[tab] = self.spans[slot].start_px - self.spans[tab].start_px;
                }
                let span = self.spans[self.tab];
                shifts.tab_px[self.tab] = self.moved_px().clamp(
                    self.spans[first].start_px - span.start_px,
                    self.spans[last].end_px - span.end_px,
                );
            }
            DragMode::Rail => shifts.run_px = self.run_shifts_px(),
        }
        shifts
    }

    /// How far each tab's run stands from where it began in rail mode: the units laid out in the
    /// shown order, with the dragged run following the pointer within the row.
    fn run_shifts_px(&self) -> Vec<f64> {
        let mut shifts = vec![0.0; self.spans.len()];
        let row_start = self.spans.first().map_or(0.0, |span| span.start_px);
        let row_end = self.spans.last().map_or(0.0, |span| span.end_px);
        let mut start = row_start;
        for unit in self.unit_order() {
            let RowUnit { first, last, .. } = self.units[unit];
            let (unit_start, unit_end) = (self.spans[first].start_px, self.spans[last].end_px);
            let shift = if unit == self.unit {
                self.moved_px()
                    .clamp(row_start - unit_start, row_end - unit_end)
            } else {
                start - unit_start
            };
            shifts[first..=last].fill(shift);
            start += unit_end - unit_start;
        }
        shifts
    }

    /// What letting go asks for; none while pressed or when nothing moved.
    pub(super) fn release(&self) -> Option<TabDrop> {
        match self.mode {
            DragMode::Pressed => None,
            DragMode::Tab => {
                let (first, last) = self.run();
                let order = self.tab_order();
                (!order.iter().copied().eq(first..=last)).then_some(TabDrop::Tabs(order))
            }
            DragMode::Rail => {
                let runs: Vec<usize> = self
                    .unit_order()
                    .into_iter()
                    .filter(|unit| self.units[*unit].movable)
                    .collect();
                let index = runs.iter().position(|unit| *unit == self.unit)?;
                let unmoved = runs
                    .iter()
                    .copied()
                    .eq((0..self.units.len()).filter(|unit| self.units[*unit].movable));
                if unmoved {
                    return None;
                }
                match index.checked_sub(1) {
                    Some(before) => Some(TabDrop::RunAfter(self.units[runs[before]].first)),
                    None => runs
                        .get(1)
                        .map(|after| TabDrop::RunBefore(self.units[*after].first)),
                }
            }
        }
    }
}

/// The row's runs of project tabs, and its tabs without a project, in order.
fn units(spans: &[DragSpan]) -> Vec<RowUnit> {
    let mut units: Vec<RowUnit> = Vec::new();
    for (index, span) in spans.iter().enumerate() {
        match units.last_mut() {
            Some(unit) if span.movable && unit.movable && !span.run.starts => unit.last = index,
            Some(_) | None => units.push(RowUnit {
                first: index,
                last: index,
                movable: span.movable,
            }),
        }
    }
    units
}

/// A tab easing from where it stood toward where the drag puts it, which may move meanwhile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Slide {
    /// How far from its heading the tab stood as the slide began.
    residual_px: f64,
    started: FrameTime,
}

impl Slide {
    pub(super) const SETTLED: Self = Self {
        residual_px: 0.0,
        started: FrameTime::from_us(0),
    };

    /// A slide from `shown_px` toward `heading_px`, starting `now`.
    pub(super) fn toward(shown_px: f64, heading_px: f64, now: FrameTime) -> Self {
        Self {
            residual_px: shown_px - heading_px,
            started: now,
        }
    }

    /// How far from its heading the tab stands at `now`.
    pub(super) fn offset_px(self, now: FrameTime) -> f64 {
        let progress = now.progress_since(self.started, OPEN_DURATION);
        self.residual_px * (1.0 - ease_out_cubic(progress))
    }

    pub(super) fn is_moving(self, now: FrameTime) -> bool {
        self.offset_px(now).abs() >= 0.5
    }
}

/// Where a tab drew as a drag ended: its run's start with the run's shift, and its own offset
/// from that start, so it slides on from there into its place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SettleFrom {
    run_px: f64,
    within_run_px: f64,
}

impl SettleFrom {
    /// Where each tab drew as a drag ended: it starts at its `starts_px`, in its run of `runs`,
    /// and drew shifted by its `shifts`, its run's part and its own.
    pub(super) fn each(starts_px: &[f64], runs: &[ProjectRun], shifts: &[(f64, f64)]) -> Vec<Self> {
        starts_px
            .iter()
            .zip(run_firsts(runs))
            .zip(shifts)
            .map(|((start_px, first), (run_shift_px, tab_shift_px))| {
                let run_start_px = starts_px[first];
                Self {
                    run_px: run_start_px + run_shift_px,
                    within_run_px: start_px + tab_shift_px - run_start_px,
                }
            })
            .collect()
    }

    /// The run's and the tab's own slides, from `now`, from where the tab drew into its place at
    /// `start_px` in a run starting at `run_start_px`.
    pub(super) fn slides(self, run_start_px: f64, start_px: f64, now: FrameTime) -> (Slide, Slide) {
        (
            Slide::toward(self.run_px, run_start_px, now),
            Slide::toward(self.within_run_px, start_px - run_start_px, now),
        )
    }
}

/// For each tab of `runs`, the first tab of its run.
pub(super) fn run_firsts(runs: &[ProjectRun]) -> Vec<usize> {
    let mut first = 0;
    runs.iter()
        .enumerate()
        .map(|(index, run)| {
            if run.starts {
                first = index;
            }
            first
        })
        .collect()
}

/// How far to scroll the row this frame while the pointer stands `from_edge_px` inside an edge of
/// its page, deeper in for faster, and nothing farther in than `zone_px`.
pub(super) fn autoscroll_step_px(from_edge_px: f64, zone_px: f64, step_max_px: f64) -> f64 {
    if zone_px <= 0.0 || from_edge_px >= zone_px {
        return 0.0;
    }
    let depth = ((zone_px - from_edge_px) / zone_px).clamp(0.0, 1.0);
    step_max_px * depth
}

#[cfg(test)]
mod tests {
    use mimux_models::SessionName;

    use super::*;

    const WIDTH: f64 = 100.0;

    /// A row of 100-pixel tabs named by `projects`, where equal letters share a project and `-`
    /// has none.
    fn spans(projects: &str) -> Vec<DragSpan> {
        let projects: Vec<char> = projects.chars().collect();
        let same = |left: char, right: char| left == right && left != '-';
        (0..projects.len())
            .map(|index| {
                #[expect(clippy::cast_precision_loss, reason = "a short test row")]
                let start_px = index as f64 * WIDTH;
                DragSpan {
                    start_px,
                    end_px: start_px + WIDTH,
                    run: ProjectRun {
                        starts: index == 0 || !same(projects[index - 1], projects[index]),
                        ends: projects
                            .get(index + 1)
                            .is_none_or(|next| !same(projects[index], *next)),
                    },
                    movable: projects[index] != '-',
                }
            })
            .collect()
    }

    /// A drag of `tab` pressed at its middle and moved by `moved_px` in one step.
    fn dragged(projects: &str, tab: usize, moved_px: f64) -> TabDrag {
        #[expect(clippy::cast_precision_loss, reason = "a short test row")]
        let press = tab as f64 * WIDTH + WIDTH / 2.0;
        let mut drag = TabDrag::press(spans(projects), tab, press).unwrap();
        drag.point(press + moved_px, 8.0);
        drag
    }

    #[test]
    fn a_drag_starts_past_the_threshold_in_tab_mode_or_in_rail_mode_for_a_lone_tab() {
        let mut drag = TabDrag::press(spans("aab"), 1, 150.0).unwrap();
        assert!(!drag.point(157.0, 8.0));
        assert_eq!(drag.mode(), DragMode::Pressed);
        assert_eq!(drag.release(), None);
        assert!(drag.point(142.0, 8.0));
        assert_eq!(drag.mode(), DragMode::Tab);

        let mut lone = TabDrag::press(spans("aab"), 2, 250.0).unwrap();
        lone.point(240.0, 8.0);
        assert_eq!(lone.mode(), DragMode::Rail);
    }

    #[test]
    fn tabs_without_a_project_start_no_drag() {
        assert!(TabDrag::press(spans("aa-"), 2, 250.0).is_none());
        assert!(TabDrag::press(spans("aa-"), 3, 350.0).is_none());
    }

    #[test]
    fn rail_mode_begins_past_the_runs_edge_and_holds_until_release() {
        let mut drag = TabDrag::press(spans("aaab"), 0, 50.0).unwrap();
        drag.point(70.0, 8.0);
        assert_eq!(drag.mode(), DragMode::Tab);
        assert!(!drag.point(299.0, 8.0));
        assert_eq!(drag.mode(), DragMode::Tab);
        assert!(drag.point(301.0, 8.0));
        assert_eq!(drag.mode(), DragMode::Rail);
        // Back inside the run, the run keeps moving.
        assert!(!drag.point(120.0, 8.0));
        assert_eq!(drag.mode(), DragMode::Rail);

        let mut leftward = TabDrag::press(spans("baa"), 2, 250.0).unwrap();
        leftward.point(150.0, 8.0);
        assert_eq!(leftward.mode(), DragMode::Tab);
        leftward.point(99.0, 8.0);
        assert_eq!(leftward.mode(), DragMode::Rail);
    }

    #[test]
    fn a_tab_lands_where_its_middle_passes_its_siblings_middles() {
        // The tab's middle starts at 50; the second sibling's middle is at 250.
        assert_eq!(dragged("aaab", 0, 99.0).order(), [0, 1, 2, 3]);
        assert_eq!(dragged("aaab", 0, 101.0).order(), [1, 0, 2, 3]);
        assert_eq!(dragged("aaab", 0, 199.0).order(), [1, 0, 2, 3]);
        assert_eq!(dragged("aaab", 0, 201.0).order(), [1, 2, 0, 3]);
        assert_eq!(dragged("aaab", 2, -101.0).order(), [0, 2, 1, 3]);
        assert_eq!(
            dragged("aaab", 0, 201.0).release(),
            Some(TabDrop::Tabs(vec![1, 2, 0]))
        );
        assert_eq!(dragged("aaab", 1, 40.0).release(), None);
    }

    #[test]
    fn siblings_make_room_and_the_dragged_tab_stays_within_its_run() {
        let drag = dragged("aaab", 0, 160.0);
        assert_eq!(
            drag.shifts(),
            DragShifts {
                run_px: vec![0.0; 4],
                tab_px: vec![160.0, -100.0, 0.0, 0.0]
            }
        );
        let mut held = TabDrag::press(spans("aaab"), 0, 90.0).unwrap();
        held.point(295.0, 8.0);
        assert_eq!(held.mode(), DragMode::Tab);
        assert_eq!(held.shifts().tab_px, [200.0, -100.0, -100.0, 0.0]);
    }

    #[test]
    fn a_run_moves_among_runs_while_tabs_without_a_project_keep_their_places() {
        // Run `aa` spans 0 to 200 with its middle at 100, the tab without a project stands at 200,
        // and `bb` and `c` follow.
        let drag = dragged("aa-bbc", 0, 400.0);
        assert_eq!(drag.mode(), DragMode::Rail);
        assert_eq!(drag.order(), [3, 4, 2, 0, 1, 5]);
        assert_eq!(
            drag.shifts(),
            DragShifts {
                run_px: vec![400.0, 400.0, 0.0, -300.0, -300.0, 0.0],
                tab_px: vec![0.0; 6]
            }
        );
        assert_eq!(drag.release(), Some(TabDrop::RunAfter(3)));

        let drag = dragged("aa-bbc", 5, -501.0);
        assert_eq!(drag.order(), [5, 2, 0, 1, 3, 4]);
        assert_eq!(drag.release(), Some(TabDrop::RunBefore(0)));
    }

    #[test]
    fn a_run_follows_the_pointer_only_within_the_row() {
        let drag = dragged("aab", 2, 300.0);
        assert_eq!(drag.shifts().run_px[2], 0.0);
        let drag = dragged("aab", 2, -300.0);
        assert_eq!(drag.shifts().run_px, [100.0, 100.0, -200.0]);
        assert_eq!(drag.release(), Some(TabDrop::RunBefore(0)));
    }

    #[test]
    fn a_run_dropped_where_it_began_moves_nothing() {
        let drag = dragged("aab", 2, -40.0);
        assert_eq!(drag.mode(), DragMode::Rail);
        assert_eq!(drag.release(), None);
        let drag = dragged("a", 0, 60.0);
        assert_eq!(drag.release(), None);
    }

    #[test]
    fn a_slide_eases_its_residual_away() {
        let start = FrameTime::from_us(0);
        let slide = Slide::toward(120.0, 20.0, start);
        assert_eq!(slide.offset_px(start), 100.0);
        let halfway = start.saturating_add(OPEN_DURATION / 2);
        let offset = slide.offset_px(halfway);
        assert!((offset - 12.5).abs() < 1e-9, "{offset}");
        assert!(slide.is_moving(halfway));
        assert!(!slide.is_moving(start.saturating_add(OPEN_DURATION)));
        assert!(!Slide::SETTLED.is_moving(start));
    }

    #[test]
    fn autoscroll_speeds_up_toward_the_edge() {
        assert_eq!(autoscroll_step_px(40.0, 40.0, 12.0), 0.0);
        assert_eq!(autoscroll_step_px(20.0, 40.0, 12.0), 6.0);
        assert_eq!(autoscroll_step_px(0.0, 40.0, 12.0), 12.0);
        assert_eq!(autoscroll_step_px(-30.0, 40.0, 12.0), 12.0);
    }

    /// Tabs `a1` and `a2` of project ATL, `b1` of project ORB, then the Settings tab.
    fn row() -> (Vec<TabRowKey>, Vec<Option<ProjectId>>) {
        let key = |name| TabRowKey::Session(session(name));
        let keys = vec![key("a1"), key("a2"), key("b1"), TabRowKey::Settings];
        let projects = vec![
            Some(project("ATL")),
            Some(project("ATL")),
            Some(project("ORB")),
            None,
        ];
        (keys, projects)
    }

    fn project(id: &str) -> ProjectId {
        ProjectId::try_new(id.to_owned()).unwrap()
    }

    fn session(name: &str) -> HostSession {
        HostSession::local(SessionName::try_new(name.to_owned()).unwrap())
    }

    #[test]
    fn a_drop_asks_the_desktop_for_its_projects_tab_order_or_place() {
        let (keys, projects) = row();
        let [a, b] = [project("ATL"), project("ORB")];
        assert_eq!(
            TabDrop::Tabs(vec![1, 0]).desktop_move(&keys, &projects, 0),
            Some(MoveDesktopTabs::Tabs {
                project: a.clone(),
                sessions: vec![session("a2"), session("a1")],
            })
        );
        assert_eq!(
            TabDrop::RunAfter(2).desktop_move(&keys, &projects, 1),
            Some(MoveDesktopTabs::Project {
                project: a.clone(),
                beside: ProjectBeside::After(b.clone()),
            })
        );
        assert_eq!(
            TabDrop::RunBefore(0).desktop_move(&keys, &projects, 2),
            Some(MoveDesktopTabs::Project {
                project: b,
                beside: ProjectBeside::Before(a),
            })
        );
    }

    #[test]
    fn a_drop_naming_a_tab_without_a_session_or_project_or_its_own_project_asks_nothing() {
        let (keys, projects) = row();
        assert_eq!(
            TabDrop::Tabs(vec![3, 0]).desktop_move(&keys, &projects, 0),
            None
        );
        assert_eq!(TabDrop::RunAfter(1).desktop_move(&keys, &projects, 0), None);
        assert_eq!(TabDrop::RunAfter(3).desktop_move(&keys, &projects, 2), None);
        assert_eq!(TabDrop::RunAfter(0).desktop_move(&keys, &projects, 3), None);
    }

    #[test]
    fn settling_tabs_start_where_they_drew_and_slide_into_their_new_places() {
        let run = |starts, ends| ProjectRun { starts, ends };
        // Run `aa` and run `b` of 100-pixel tabs; the drag drew run `aa` 30 pixels right and its
        // first tab another 60 within it.
        let from = SettleFrom::each(
            &[0.0, 100.0, 200.0],
            &[run(true, false), run(false, true), run(true, true)],
            &[(30.0, 60.0), (30.0, 0.0), (0.0, 0.0)],
        );
        let now = FrameTime::from_us(0);
        let end = now.saturating_add(OPEN_DURATION);
        // The drop swapped the run's tabs: the first now starts at 100 and the second at 0.
        for (from, start_px, drawn_px) in [(from[0], 100.0, 90.0), (from[1], 0.0, 130.0)] {
            let (run_slide, tab_slide) = from.slides(0.0, start_px, now);
            assert_eq!(
                start_px + run_slide.offset_px(now) + tab_slide.offset_px(now),
                drawn_px
            );
            // The run's underline starts where it drew too.
            assert_eq!(run_slide.offset_px(now), 30.0);
            assert_eq!(run_slide.offset_px(end) + tab_slide.offset_px(end), 0.0);
        }
        let (run_slide, tab_slide) = from[2].slides(200.0, 200.0, now);
        assert!(!run_slide.is_moving(now) && !tab_slide.is_moving(now));
    }
}
