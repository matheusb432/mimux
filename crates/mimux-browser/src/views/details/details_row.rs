//! Home's first row, after the MUX-0337 "Lead with what waits" pick: while anything needs the user,
//! a yellow title says what, such as "3 agents and 3 rounds need you", over "Details · 3 working
//! · 3 done"; otherwise "Details" over the counts.

use leptos::prelude::*;
use leptos_i18n::td_string;
use mimux_i18n::Locale;
use mimux_models::apps::items::AppItemCountLabel;

use super::details_labels::{agents_text, items_text, need_you_text};
use crate::shared::ui::{chevron::Chevron, list_row::ListRow, lucide_icon::LucideIcon};

/// What Home's row counts of the agents and the apps' items it knows.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct DetailsTally {
    pub(crate) agents_need_you: usize,
    /// Each app's items that need the user, in configuration order, with the nouns it counts
    /// them with.
    pub(crate) apps_need_you: Vec<(usize, Option<AppItemCountLabel>)>,
    /// Agents and items at work.
    pub(crate) working: usize,
    pub(crate) done: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum DetailsRowState {
    Loading,
    /// Neither agents nor apps report here.
    Unavailable,
    Known(DetailsTally),
}

/// The row's two lines, and whether they lead with what needs the user.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DetailsRowText {
    pub(crate) title: String,
    pub(crate) counts: String,
    pub(crate) needs_you: bool,
}

impl DetailsRowText {
    pub(crate) fn new(locale: Locale, state: &DetailsRowState) -> Self {
        let title = td_string!(locale, details.title).to_owned();
        let tally = match state {
            DetailsRowState::Loading => {
                return Self {
                    title,
                    counts: td_string!(locale, details.summary_loading).to_owned(),
                    needs_you: false,
                };
            }
            DetailsRowState::Unavailable => {
                return Self {
                    title,
                    counts: td_string!(locale, details.summary_unavailable).to_owned(),
                    needs_you: false,
                };
            }
            DetailsRowState::Known(tally) => tally,
        };
        let mut subjects = Vec::new();
        if tally.agents_need_you > 0 {
            subjects.push((
                tally.agents_need_you,
                agents_text(locale, tally.agents_need_you),
            ));
        }
        subjects.extend(
            tally
                .apps_need_you
                .iter()
                .filter(|(count, _)| *count > 0)
                .map(|(count, label)| (*count, items_text(locale, *count, label.as_ref()))),
        );
        let progress = [
            (
                tally.working,
                td_string!(locale, agents.summary_working, count = tally.working),
            ),
            (
                tally.done,
                td_string!(locale, agents.summary_done, count = tally.done),
            ),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(_, text)| text);
        if let Some(needs_you) = need_you_text(locale, &subjects) {
            return Self {
                title: needs_you,
                counts: std::iter::once(title)
                    .chain(progress)
                    .collect::<Vec<_>>()
                    .join(" · "),
                needs_you: true,
            };
        }
        let counts = progress.collect::<Vec<_>>();
        Self {
            title,
            counts: if counts.is_empty() {
                td_string!(locale, details.summary_none).to_owned()
            } else {
                counts.join(" · ")
            },
            needs_you: false,
        }
    }
}

#[component]
pub(crate) fn DetailsRow(
    #[prop(into)] text: Signal<DetailsRowText>,
    on_open: Callback<()>,
) -> impl IntoView {
    let needs_you = move || text.with(|text| text.needs_you).to_string();
    view! {
        <div class="details-row">
            <ListRow on_click=on_open>
                <span class="details-row-icon" data-needs-you=needs_you>
                    <LucideIcon icon=icondata::LuLayoutList size=18 />
                </span>
                <span class="details-row-text">
                    <span class="details-row-title" data-needs-you=needs_you>
                        {move || text.with(|text| text.title.clone())}
                    </span>
                    <span class="details-row-counts">
                        {move || text.with(|text| text.counts.clone())}
                    </span>
                </span>
                <Chevron />
            </ListRow>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::details::details_labels::test_rounds;

    fn text(tally: DetailsTally) -> (String, String, bool) {
        let text = DetailsRowText::new(Locale::en, &DetailsRowState::Known(tally));
        (text.title, text.counts, text.needs_you)
    }

    fn owned(title: &str, counts: &str, needs_you: bool) -> (String, String, bool) {
        (title.to_owned(), counts.to_owned(), needs_you)
    }

    #[test]
    fn the_title_says_what_needs_you_over_the_rest() {
        assert_eq!(
            text(DetailsTally {
                agents_need_you: 2,
                working: 1,
                ..DetailsTally::default()
            }),
            owned("2 agents need you", "Details · 1 working", true),
            "agents only"
        );
        assert_eq!(
            text(DetailsTally {
                apps_need_you: vec![(1, Some(test_rounds()))],
                done: 2,
                ..DetailsTally::default()
            }),
            owned("1 round needs you", "Details · 2 done", true),
            "one app item"
        );
        assert_eq!(
            text(DetailsTally {
                apps_need_you: vec![(3, Some(test_rounds())), (0, None)],
                ..DetailsTally::default()
            }),
            owned("3 rounds need you", "Details", true),
            "several items, and an app with none"
        );
        assert_eq!(
            text(DetailsTally {
                agents_need_you: 3,
                apps_need_you: vec![(3, Some(test_rounds()))],
                working: 3,
                done: 3,
            }),
            owned(
                "3 agents and 3 rounds need you",
                "Details · 3 working · 3 done",
                true
            ),
            "both"
        );
    }

    #[test]
    fn without_anything_waiting_the_title_is_details_over_the_counts() {
        assert_eq!(
            text(DetailsTally {
                apps_need_you: vec![(0, Some(test_rounds()))],
                working: 3,
                done: 3,
                ..DetailsTally::default()
            }),
            owned("Details", "3 working · 3 done", false)
        );
        assert_eq!(
            text(DetailsTally::default()),
            owned("Details", "Nothing running", false)
        );
        let loading = DetailsRowText::new(Locale::en, &DetailsRowState::Loading);
        assert_eq!(
            (loading.title.as_str(), loading.needs_you),
            ("Details", false)
        );
    }
}
