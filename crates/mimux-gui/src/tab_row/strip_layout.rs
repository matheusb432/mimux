//! Where the tab strip places its tabs and their projects' underlines as each tab stands between
//! gone and shown. Tabs share the strip's width by presence, never below the widest live tab's
//! minimum, then the strip scrolls. A tab at nothing lays out as the strip without it and a tab
//! at its full share as the settled strip, so nothing jumps as tabs come and go, except that a
//! tab between two tabs of another project splits their run while it shows.

use mimux_gui::window_shell::row::ProjectRun;

/// Space between neighboring tabs of one project.
const TAB_GAP_PX: f64 = 3.0;
/// Space after a run's last tab.
const RUN_GAP_PX: f64 = 10.0;
/// How far a run's underline stops short of its outer tabs' edges.
const UNDERLINE_INSET_PX: f64 = 4.0;
/// A tab's content shows only above this presence, so a nearly gone tab leaves no sliver of
/// clipped text while its room closes, and a coming tab's room opens before its content shows.
const CONTENT_PRESENCE_MIN: f64 = 0.25;

/// One tab of the strip, in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct StripTab {
    /// How much of its share the tab takes, from 0 to 1.
    pub(super) presence: f64,
    pub(super) leaving: bool,
    pub(super) content_min_px: i32,
    /// Its place in its run among the strip's tabs, leaving ones included.
    pub(super) run: ProjectRun,
}

/// Where one tab's content goes, and how it draws.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct TabPlace {
    pub(super) x_px: i32,
    /// At least the content's minimum.
    pub(super) width_px: i32,
    /// How much of the content shows from its start; less than `width_px` clips it.
    pub(super) shown_px: i32,
    pub(super) opacity: f64,
}

/// One run's underline, beneath the tabs from `first` to `last`, as opaque as its most opaque
/// tab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RunUnderline {
    pub(super) first: usize,
    pub(super) last: usize,
    pub(super) start_px: f64,
    pub(super) end_px: f64,
    pub(super) opacity: f64,
}

/// The narrowest strip that leaves every live tab its content's minimum and a run's gap, which
/// a tab keeps whichever neighbor comes or goes, so the strip's width moves only with presence.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a strip of at most a few dozen tabs' minimums"
)]
pub(super) fn width_min(tabs: &[StripTab]) -> i32 {
    let content_min = tabs
        .iter()
        .filter(|tab| !tab.leaving)
        .map(|tab| tab.content_min_px)
        .max()
        .unwrap_or_default();
    (presence_total(tabs) * (f64::from(content_min) + RUN_GAP_PX)).ceil() as i32
}

/// The scroll nearest `value_px` that shows `start_px` to `end_px` in a page `page_px` wide, or
/// the start of what does not fit.
pub(super) fn scroll_showing(value_px: f64, page_px: f64, start_px: f64, end_px: f64) -> f64 {
    if end_px - start_px >= page_px {
        return start_px;
    }
    value_px.clamp(end_px - page_px, start_px)
}

/// Places `tabs` across a strip `width_px` wide, with every run's underline.
pub(super) fn lay_out(tabs: &[StripTab], width_px: i32) -> (Vec<TabPlace>, Vec<RunUnderline>) {
    let gaps = gaps(tabs);
    // A floor of one tab's share lets a last tab leaving, or a first one coming, shrink or grow
    // instead of filling the strip.
    let share = f64::from(width_px) / presence_total(tabs).max(1.0);
    let mut start = 0.0;
    let mut places = Vec::with_capacity(tabs.len());
    let mut content_ends = Vec::with_capacity(tabs.len());
    for (tab, gap) in tabs.iter().zip(&gaps) {
        let content_end = start + tab.presence * share - gap;
        let x_px = round_px(start);
        let shown_px = (round_px(content_end) - x_px).max(0);
        places.push(TabPlace {
            x_px,
            width_px: shown_px.max(tab.content_min_px),
            shown_px,
            opacity: ((tab.presence - CONTENT_PRESENCE_MIN) / (1.0 - CONTENT_PRESENCE_MIN))
                .clamp(0.0, 1.0),
        });
        content_ends.push(content_end);
        start += tab.presence * share;
    }
    let mut underlines = Vec::new();
    let mut first = 0;
    for (index, tab) in tabs.iter().enumerate() {
        if tab.run.starts {
            first = index;
        }
        if tab.run.ends {
            underlines.push(RunUnderline {
                first,
                last: index,
                start_px: f64::from(places[first].x_px) + UNDERLINE_INSET_PX,
                end_px: content_ends[index].round() - UNDERLINE_INSET_PX,
                opacity: places[first..=index]
                    .iter()
                    .map(|place| place.opacity)
                    .fold(0.0, f64::max),
            });
        }
    }
    (places, underlines)
}

/// The space after each tab: a run's last tab keeps a run's gap, and a tab inside a run widens
/// its gap toward one as the tabs after it in the run leave.
fn gaps(tabs: &[StripTab]) -> Vec<f64> {
    let mut gaps = vec![RUN_GAP_PX; tabs.len()];
    let mut run_end_share = 1.0;
    for (index, tab) in tabs.iter().enumerate().rev() {
        match tabs.get(index + 1) {
            Some(next) if !tab.run.ends => run_end_share *= 1.0 - next.presence,
            Some(_) | None => run_end_share = 1.0,
        }
        gaps[index] = TAB_GAP_PX + (RUN_GAP_PX - TAB_GAP_PX) * run_end_share;
    }
    gaps
}

fn presence_total(tabs: &[StripTab]) -> f64 {
    tabs.iter().map(|tab| tab.presence).sum()
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "strip positions far below i32's range"
)]
fn round_px(position: f64) -> i32 {
    position.round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: i32 = 900;
    const MIN: i32 = 40;

    /// A tab alone in its run, unless [`with_runs`] marks others.
    fn tab(presence: f64) -> StripTab {
        StripTab {
            presence,
            leaving: false,
            content_min_px: MIN,
            run: ProjectRun {
                starts: true,
                ends: true,
            },
        }
    }

    /// Marks runs over `tabs` by `projects`, where equal letters share a project and `-` has none.
    fn with_runs(mut tabs: Vec<StripTab>, projects: &str) -> Vec<StripTab> {
        let projects: Vec<char> = projects.chars().collect();
        let same = |left: char, right: char| left == right && left != '-';
        for (index, tab) in tabs.iter_mut().enumerate() {
            tab.run = ProjectRun {
                starts: index == 0 || !same(projects[index - 1], projects[index]),
                ends: projects
                    .get(index + 1)
                    .is_none_or(|next| !same(projects[index], *next)),
            };
        }
        tabs
    }

    /// The places and underlines of the tabs `projects` names, all settled except the one at
    /// `moving`, which stands at `presence`; underlines are named by their tabs' places.
    fn strip(projects: &str, moving: usize, presence: f64) -> (Vec<TabPlace>, Vec<(f64, f64)>) {
        let tabs: Vec<_> = (0..projects.len())
            .map(|index| tab(if index == moving { presence } else { 1.0 }))
            .collect();
        let (places, underlines) = lay_out(&with_runs(tabs, projects), WIDTH);
        let underlines = underlines
            .iter()
            .filter(|underline| underline.end_px - underline.start_px > 0.0)
            .map(|underline| (underline.start_px, underline.end_px))
            .collect();
        (places, underlines)
    }

    /// The strip of `projects` without the tab at `index`.
    fn strip_without(projects: &str, index: usize) -> (Vec<TabPlace>, Vec<(f64, f64)>) {
        let mut projects: Vec<char> = projects.chars().collect();
        projects.remove(index);
        strip(&projects.into_iter().collect::<String>(), usize::MAX, 1.0)
    }

    #[test]
    fn settled_tabs_share_the_width_down_to_their_minimum_then_scroll() {
        let tabs = with_runs(vec![tab(1.0); 3], "aab");
        let (places, _) = lay_out(&tabs, WIDTH);
        assert_eq!(
            places
                .iter()
                .map(|place| (place.x_px, place.shown_px))
                .collect::<Vec<_>>(),
            [(0, 297), (300, 290), (600, 290)]
        );
        assert_eq!(width_min(&tabs), 3 * (MIN + 10));
        let many = vec![tab(1.0); 30];
        let (places, _) = lay_out(&many, width_min(&many));
        assert!(places.iter().all(|place| place.shown_px == MIN));
    }

    #[test]
    fn a_tab_at_nothing_lays_out_as_the_strip_without_it() {
        // Run starts, middles, and ends, lone tabs, the strip's ends, and tabs without projects.
        for (projects, index) in [
            ("aaab", 0),
            ("aaab", 1),
            ("aaab", 2),
            ("abc", 1),
            ("abc", 0),
            ("abc", 2),
            ("aa", 1),
            ("a-a-", 3),
            ("-b-", 0),
        ] {
            let (mut places, underlines) = strip(projects, index, 0.0);
            assert_eq!(
                places.remove(index).shown_px,
                0,
                "{projects} without {index}"
            );
            let (places_without, underlines_without) = strip_without(projects, index);
            let shown = |places: &[TabPlace]| {
                places
                    .iter()
                    .map(|place| (place.x_px, place.shown_px))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                shown(&places),
                shown(&places_without),
                "{projects} without {index}"
            );
            assert_eq!(underlines, underlines_without, "{projects} without {index}");
        }
    }

    #[test]
    fn a_tab_between_tabs_of_another_project_splits_their_run() {
        let (_, underlines) = strip("aba", 1, 0.0);
        let (_, underlines_without) = strip_without("aba", 1);
        assert_eq!(underlines.len(), 2);
        assert_eq!(underlines_without.len(), 1);
    }

    #[test]
    fn a_growing_tab_moves_its_neighbors_steadily() {
        let positions = |presence| {
            let (places, underlines) = strip("aab", 1, presence);
            (places[2].x_px, underlines[0].1)
        };
        let mut previous = positions(0.0);
        for step in 1..=20 {
            let current = positions(f64::from(step) / 20.0);
            assert!(current.0 > previous.0 && current.1 > previous.1);
            assert!(current.0 - previous.0 <= 12, "{previous:?} to {current:?}");
            previous = current;
        }
    }

    #[test]
    fn a_last_tab_leaving_shrinks_instead_of_filling_the_strip() {
        let (places, _) = lay_out(&[tab(0.5)], WIDTH);
        assert_eq!(places[0].shown_px, WIDTH / 2 - 10);
        let (places, _) = lay_out(&[tab(1.0), tab(0.5)], WIDTH);
        assert_eq!((places[0].shown_px, places[1].x_px), (590, 600));
    }

    #[test]
    fn content_shows_only_once_its_tab_has_room() {
        let tabs = with_runs(vec![tab(1.0), tab(0.2), tab(0.625)], "aab");
        let (places, underlines) = lay_out(&tabs, WIDTH);
        let opacities: Vec<f64> = places.iter().map(|place| place.opacity).collect();
        assert_eq!(opacities, [1.0, 0.0, 0.5]);
        assert_eq!(underlines[0].opacity, 1.0);
        assert_eq!(underlines[1].opacity, 0.5);
    }

    #[test]
    fn content_narrower_than_its_minimum_is_clipped_not_squeezed() {
        let (places, _) = lay_out(&[tab(1.0), tab(0.05)], WIDTH);
        assert_eq!(places[1].width_px, MIN);
        assert!(places[1].shown_px < MIN);
    }

    #[test]
    fn scrolling_shows_a_tab_from_the_nearest_side() {
        assert_eq!(scroll_showing(100.0, 400.0, 450.0, 520.0), 120.0);
        assert_eq!(scroll_showing(600.0, 400.0, 450.0, 520.0), 450.0);
        assert_eq!(scroll_showing(200.0, 400.0, 450.0, 520.0), 200.0);
        assert_eq!(scroll_showing(0.0, 400.0, 450.0, 900.0), 450.0);
    }

    #[test]
    fn leaving_tabs_lend_no_minimum() {
        let mut tabs = vec![tab(1.0), tab(0.5)];
        tabs[1].content_min_px = 4 * MIN;
        tabs[1].leaving = true;
        assert_eq!(width_min(&tabs), 75);
    }
}
