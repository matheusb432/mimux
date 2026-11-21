//! A Start panel's choices: Agent and Effort rows whose tap opens a menu of pwf's values beside
//! them, the Model field, the snippets as toggles, and the prompt field. A choice left to pwf
//! shows the value pwf uses, marked default.

use leptos::{ev, html, prelude::*};
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::task_session::{
    AgentChoice, AgentModelName, TaskSessionEffort, TaskSessionOptions, TaskSessionSnippet,
};

use super::{session_choices::SessionChoicesDraft, session_choices_control::SessionChoicesControl};
use crate::shared::ui::lucide_icon::LucideIcon;

const MODEL_RECENTS_LIST_ID: &str = "task-session-model-recents";
const PROMPT_RECENTS_LIST_ID: &str = "task-session-prompt-recents";
/// The space a choice menu keeps from the panel's edges and from its row.
const CHOICE_MENU_MARGIN_PX: f64 = 8.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ChoiceMenuKind {
    Agent,
    Effort,
}

/// Where an open choice menu shows in its panel: on the side of its row with more room, at most
/// as tall as that room, scrolling past it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ChoiceMenuPlacement {
    /// Its bottom edge this far above the panel's bottom.
    Above { bottom_px: f64, height_max_px: f64 },
    /// Its top edge this far below the panel's top.
    Below { top_px: f64, height_max_px: f64 },
}

impl ChoiceMenuPlacement {
    /// For a row spanning `row_top_px` to `row_bottom_px` from the top of a panel
    /// `panel_height_px` tall.
    fn new(row_top_px: f64, row_bottom_px: f64, panel_height_px: f64) -> Self {
        let room_above = row_top_px - 2.0 * CHOICE_MENU_MARGIN_PX;
        let room_below = panel_height_px - row_bottom_px - 2.0 * CHOICE_MENU_MARGIN_PX;
        if room_above >= room_below {
            Self::Above {
                bottom_px: panel_height_px - row_top_px + CHOICE_MENU_MARGIN_PX,
                height_max_px: room_above.max(0.0),
            }
        } else {
            Self::Below {
                top_px: row_bottom_px + CHOICE_MENU_MARGIN_PX,
                height_max_px: room_below.max(0.0),
            }
        }
    }

    fn style(self) -> String {
        match self {
            Self::Above {
                bottom_px,
                height_max_px,
            } => format!("bottom: {bottom_px}px; max-height: {height_max_px}px"),
            Self::Below {
                top_px,
                height_max_px,
            } => format!("top: {top_px}px; max-height: {height_max_px}px"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ChoiceMenuOpen {
    kind: ChoiceMenuKind,
    placement: ChoiceMenuPlacement,
}

/// One entry of a choice menu: pwf's default, shown as the value pwf uses, or a value.
#[derive(Clone, Debug, Eq, PartialEq)]
struct ChoiceMenuEntry {
    label: String,
    is_default: bool,
    checked: bool,
}

/// The value pwf uses for the agent when the draft leaves it.
fn default_agent_label(options: &TaskSessionOptions) -> String {
    options.defaults.agent.to_string()
}

/// The model the session runs given the draft: the typed one, else pwf's default for its agent.
fn session_model(
    draft: &SessionChoicesDraft,
    options: &TaskSessionOptions,
) -> Option<AgentModelName> {
    draft
        .model_name()
        .or_else(|| options.defaults.model_for(draft.agent.as_ref()).cloned())
}

/// The effort pwf uses when the draft leaves it, which follows the session's model.
fn default_effort(draft: &SessionChoicesDraft, options: &TaskSessionOptions) -> TaskSessionEffort {
    options
        .defaults
        .effort_for(session_model(draft, options).as_ref())
}

fn agent_entries(
    draft: &SessionChoicesDraft,
    options: &TaskSessionOptions,
) -> Vec<(Option<AgentChoice>, ChoiceMenuEntry)> {
    options
        .agent_entries()
        .into_iter()
        .map(|agent| {
            let entry = ChoiceMenuEntry {
                label: agent
                    .as_ref()
                    .map_or_else(|| default_agent_label(options), ToString::to_string),
                is_default: agent.is_none(),
                checked: draft.agent == agent,
            };
            (agent, entry)
        })
        .collect()
}

fn effort_entries(
    draft: &SessionChoicesDraft,
    options: &TaskSessionOptions,
) -> Vec<(Option<TaskSessionEffort>, ChoiceMenuEntry)> {
    options
        .effort_entries()
        .into_iter()
        .map(|effort| {
            let entry = ChoiceMenuEntry {
                label: effort
                    .unwrap_or_else(|| default_effort(draft, options))
                    .to_string(),
                is_default: effort.is_none(),
                checked: draft.effort == effort,
            };
            (effort, entry)
        })
        .collect()
}

/// A choice row's value: the chosen one, or the one pwf uses marked default; `None` before pwf's
/// options are read.
fn agent_value(
    draft: &SessionChoicesDraft,
    options: Option<&TaskSessionOptions>,
) -> Option<(String, bool)> {
    match (&draft.agent, options) {
        (Some(agent), _) => Some((agent.to_string(), false)),
        (None, Some(options)) => Some((default_agent_label(options), true)),
        (None, None) => None,
    }
}

fn effort_value(
    draft: &SessionChoicesDraft,
    options: Option<&TaskSessionOptions>,
) -> Option<(String, bool)> {
    match (draft.effort, options) {
        (Some(effort), _) => Some((effort.to_string(), false)),
        (None, Some(options)) => Some((default_effort(draft, options).to_string(), true)),
        (None, None) => None,
    }
}

/// The model pwf uses when the field is blank, or `None` when it leaves the model to the agent.
fn default_model(
    draft: &SessionChoicesDraft,
    options: &TaskSessionOptions,
) -> Option<AgentModelName> {
    options.defaults.model_for(draft.agent.as_ref()).cloned()
}

/// The rows, in a panel's scrolling body.
#[component]
pub(super) fn SessionChoicesRows(
    control: SessionChoicesControl,
    menu: RwSignal<Option<ChoiceMenuOpen>>,
    #[prop(into)] disabled: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let (draft, options) = (control.draft, control.options);
    let agent = Memo::new(move |_| {
        draft.with(|draft| options.with(|options| agent_value(draft, options.as_ref())))
    });
    let effort = Memo::new(move |_| {
        draft.with(|draft| options.with(|options| effort_value(draft, options.as_ref())))
    });
    view! {
        <div class="task-session-choices">
            <ChoiceRow
                kind=ChoiceMenuKind::Agent
                label=Signal::derive(move || t_string!(i18n, tasks.choice_agent).to_owned())
                value=agent
                control
                menu
                disabled
            />
            <ChoiceRow
                kind=ChoiceMenuKind::Effort
                label=Signal::derive(move || t_string!(i18n, tasks.choice_effort).to_owned())
                value=effort
                control
                menu
                disabled
            />
            <ModelRow control disabled />
        </div>
        <SnippetToggles control disabled />
        <input
            type="text"
            class="task-session-input task-session-prompt-field"
            list=PROMPT_RECENTS_LIST_ID
            autocomplete="off"
            enterkeyhint="done"
            aria-label=move || t_string!(i18n, tasks.choice_prompt)
            placeholder=move || t_string!(i18n, tasks.choice_prompt)
            disabled=move || disabled.get()
            prop:value=move || draft.with(|draft| draft.prompt.clone())
            on:input=move |event| {
                let text = event_target_value(&event);
                draft.update(|draft| draft.prompt = text);
            }
        />
        <RecentValues
            id=MODEL_RECENTS_LIST_ID
            values=Signal::derive(move || {
                control
                    .remembered
                    .with(|remembered| {
                        remembered
                            .model_recents()
                            .iter()
                            .map(|model| model.as_str().to_owned())
                            .collect()
                    })
            })
        />
        <RecentValues
            id=PROMPT_RECENTS_LIST_ID
            values=Signal::derive(move || {
                control
                    .remembered
                    .with(|remembered| {
                        remembered
                            .prompt_recents()
                            .iter()
                            .map(|prompt| prompt.as_str().to_owned())
                            .collect()
                    })
            })
        />
    }
}

/// The Agent or Effort row, whose tap opens its menu beside it, or closes it.
#[component]
fn ChoiceRow(
    kind: ChoiceMenuKind,
    label: Signal<String>,
    value: Memo<Option<(String, bool)>>,
    control: SessionChoicesControl,
    menu: RwSignal<Option<ChoiceMenuOpen>>,
    disabled: Signal<bool>,
) -> impl IntoView {
    let row = NodeRef::<html::Button>::new();
    let expanded = Memo::new(move |_| menu.with(|open| open.is_some_and(|open| open.kind == kind)));
    let toggle = move |_| {
        if expanded.get_untracked() {
            menu.set(None);
        } else if let Some(placement) = row.get_untracked().and_then(|row| menu_placement(&row)) {
            menu.set(Some(ChoiceMenuOpen { kind, placement }));
        }
    };
    view! {
        <button
            type="button"
            class="task-session-choice"
            node_ref=row
            aria-haspopup="menu"
            aria-expanded=move || expanded.get().to_string()
            disabled=move || disabled.get() || control.options.with(Option::is_none)
            on:click=toggle
        >
            <span class="task-session-choice-label">{move || label.get()}</span>
            <ChoiceValue value />
            <LucideIcon icon=icondata::LuChevronDown size=15 />
        </button>
    }
}

/// Where the menu of `row` shows in the panel holding it.
fn menu_placement(row: &web_sys::Element) -> Option<ChoiceMenuPlacement> {
    let panel = row.closest(".task-session-panel").ok().flatten()?;
    let (row_box, panel_box) = (
        row.get_bounding_client_rect(),
        panel.get_bounding_client_rect(),
    );
    Some(ChoiceMenuPlacement::new(
        row_box.top() - panel_box.top(),
        row_box.bottom() - panel_box.top(),
        panel_box.height(),
    ))
}

/// The model field; blank, it shows the model pwf runs, marked default.
#[component]
fn ModelRow(control: SessionChoicesControl, disabled: Signal<bool>) -> impl IntoView {
    let i18n = use_i18n();
    let (draft, options) = (control.draft, control.options);
    let model_default = Memo::new(move |_| {
        draft.with(|draft| {
            options.with(|options| {
                options
                    .as_ref()
                    .map(|options| default_model(draft, options))
            })
        })
    });
    let blank = Memo::new(move |_| draft.with(|draft| draft.model.trim().is_empty()));
    view! {
        <label class="task-session-choice task-session-choice-field">
            <span class="task-session-choice-label">
                {move || t_string!(i18n, tasks.choice_model)}
            </span>
            <span class="task-session-model">
                <input
                    type="text"
                    class="task-session-input"
                    list=MODEL_RECENTS_LIST_ID
                    autocapitalize="off"
                    autocomplete="off"
                    spellcheck="false"
                    enterkeyhint="done"
                    disabled=move || disabled.get()
                    prop:value=move || draft.with(|draft| draft.model.clone())
                    on:input=move |event| {
                        let text = event_target_value(&event);
                        draft.update(|draft| draft.model = text);
                    }
                />
                <Show when=move || blank.get() && model_default.with(Option::is_some)>
                    <span class="task-session-model-default" aria-hidden="true">
                        {move || match model_default.get().flatten() {
                            Some(model) => model.as_str().to_owned(),
                            None => t_string!(i18n, tasks.choice_model_own).to_owned(),
                        }}
                        <small class="task-session-default">
                            {move || t_string!(i18n, tasks.choice_default)}
                        </small>
                    </span>
                </Show>
            </span>
        </label>
    }
}

/// A field's suggestions: the values started sessions used, most recent first.
#[component]
fn RecentValues(id: &'static str, values: Signal<Vec<String>>) -> impl IntoView {
    view! {
        <datalist id=id>
            <For
                each=move || values.get()
                key=Clone::clone
                children=|value| view! { <option value=value></option> }
            />
        </datalist>
    }
}

/// A row's value, marked default when pwf picks it, or a placeholder until pwf's options are read.
#[component]
fn ChoiceValue(value: Memo<Option<(String, bool)>>) -> impl IntoView {
    let i18n = use_i18n();
    let is_default = Memo::new(move |_| {
        value.with(|value| value.as_ref().is_some_and(|(_, is_default)| *is_default))
    });
    view! {
        <span
            class="task-session-choice-value"
            class:task-session-choice-value-default=move || is_default.get()
        >
            {move || value.get().map_or_else(|| "…".to_owned(), |(label, _)| label)}
            <Show when=move || is_default.get()>
                <small class="task-session-default">
                    {move || t_string!(i18n, tasks.choice_default)}
                </small>
            </Show>
        </span>
    }
}

/// pwf's snippets in its order, each a toggle; the worktree snippet says what it does, and the
/// others show their text when hovered.
#[component]
fn SnippetToggles(control: SessionChoicesControl, disabled: Signal<bool>) -> impl IntoView {
    let i18n = use_i18n();
    let offered = Memo::new(move |_| {
        control.options.with(|options| {
            options
                .as_ref()
                .map_or_else(Vec::new, |options| options.snippets.clone())
        })
    });
    view! {
        <Show when=move || offered.with(|offered| !offered.is_empty())>
            <div
                class="task-session-snippets"
                role="group"
                aria-label=move || t_string!(i18n, tasks.choice_snippets)
            >
                <span class="task-session-snippets-label" aria-hidden="true">
                    {move || t_string!(i18n, tasks.choice_snippets)}
                </span>
                <For
                    each=move || offered.get()
                    key=|snippet| snippet.id.clone()
                    children=move |snippet| view! { <SnippetToggle snippet control disabled /> }
                />
            </div>
        </Show>
    }
}

#[component]
fn SnippetToggle(
    snippet: TaskSessionSnippet,
    control: SessionChoicesControl,
    disabled: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let id = snippet.id.clone();
    let on_id = id.clone();
    let on = Memo::new(move |_| control.draft.with(|draft| draft.has_snippet(&on_id)));
    let is_worktree = snippet.text.is_none();
    let shown_id = id.as_str().to_owned();
    let label = move || {
        if is_worktree {
            format!("{shown_id} {}", t_string!(i18n, tasks.choice_worktree))
        } else {
            shown_id.clone()
        }
    };
    let toggle = move |_| {
        control.options.with_untracked(|options| {
            if let Some(options) = options {
                control
                    .draft
                    .update(|draft| draft.toggle_snippet(&id, options));
            }
        });
    };
    view! {
        <button
            type="button"
            class="task-session-snippet"
            aria-pressed=move || on.get().to_string()
            aria-label=label
            title=snippet.text.clone()
            disabled=move || disabled.get()
            on:click=toggle
        >
            <Show when=move || on.get()>
                <LucideIcon icon=icondata::LuCheck size=14 />
            </Show>
            {snippet.id.as_str().to_owned()}
            {is_worktree
                .then(|| {
                    view! {
                        <small class="task-session-default">
                            {move || t_string!(i18n, tasks.choice_worktree)}
                        </small>
                    }
                })}
        </button>
    }
}

/// The open menu's entries, each with what picking it does: set the choice and close the menu.
fn menu_entries(
    kind: ChoiceMenuKind,
    control: SessionChoicesControl,
    menu: RwSignal<Option<ChoiceMenuOpen>>,
) -> Option<Vec<(ChoiceMenuEntry, Callback<()>)>> {
    let draft = control.draft;
    let pick = move |apply: Box<dyn Fn(&mut SessionChoicesDraft) + Send + Sync>| {
        Callback::new(move |()| {
            draft.update(|draft| apply(draft));
            menu.set(None);
        })
    };
    draft.with_untracked(|current| {
        control.options.with_untracked(|options| {
            let options = options.as_ref()?;
            Some(match kind {
                ChoiceMenuKind::Agent => agent_entries(current, options)
                    .into_iter()
                    .map(|(agent, entry)| {
                        (
                            entry,
                            pick(Box::new(move |draft| draft.agent.clone_from(&agent))),
                        )
                    })
                    .collect(),
                ChoiceMenuKind::Effort => effort_entries(current, options)
                    .into_iter()
                    .map(|(effort, entry)| {
                        (entry, pick(Box::new(move |draft| draft.effort = effort)))
                    })
                    .collect(),
            })
        })
    })
}

/// The open choice menu, over the panel beside its row; a pick, a tap outside, or Escape closes
/// it.
#[component]
pub(super) fn SessionChoiceMenu(
    control: SessionChoicesControl,
    menu: RwSignal<Option<ChoiceMenuOpen>>,
) -> impl IntoView {
    let i18n = use_i18n();
    move || {
        let open = menu.get()?;
        let entries = menu_entries(open.kind, control, menu)?;
        let locale = i18n.get_locale_untracked();
        let checked_item = NodeRef::<html::Button>::new();
        Effect::new(move |_| {
            if let Some(item) = checked_item.get() {
                let _ = item.focus();
            }
        });
        let close_on_escape = move |event: ev::KeyboardEvent| {
            if event.key() == "Escape" {
                event.stop_propagation();
                menu.set(None);
            }
        };
        Some(view! {
            <div
                class="task-session-menu-scrim"
                aria-hidden="true"
                on:click=move |_| menu.set(None)
            ></div>
            <div
                class="task-session-menu"
                role="menu"
                aria-label=menu_label(locale, open.kind)
                style=open.placement.style()
                on:keydown=close_on_escape
            >
                {entries
                    .into_iter()
                    .map(|(entry, pick)| {
                        let item = if entry.checked { checked_item } else { NodeRef::new() };
                        view! { <ChoiceMenuItem entry pick item locale /> }
                    })
                    .collect_view()}
            </div>
        })
    }
}

#[component]
fn ChoiceMenuItem(
    entry: ChoiceMenuEntry,
    pick: Callback<()>,
    item: NodeRef<html::Button>,
    locale: Locale,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="task-session-menu-item"
            role="menuitemradio"
            node_ref=item
            aria-checked=entry.checked.to_string()
            on:click=move |_| pick.run(())
        >
            <span class="task-session-menu-check" aria-hidden="true">
                {entry.checked.then(|| view! { <LucideIcon icon=icondata::LuCheck size=16 /> })}
            </span>
            {entry.label}
            {entry
                .is_default
                .then(|| {
                    view! {
                        <small class="task-session-default">
                            {td_string!(locale, tasks.choice_default)}
                        </small>
                    }
                })}
        </button>
    }
}

fn menu_label(locale: Locale, kind: ChoiceMenuKind) -> &'static str {
    match kind {
        ChoiceMenuKind::Agent => td_string!(locale, tasks.choice_agent),
        ChoiceMenuKind::Effort => td_string!(locale, tasks.choice_effort),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_opens_on_the_side_of_its_row_with_more_room_and_fits_within_it() {
        assert_eq!(
            ChoiceMenuPlacement::new(400.0, 444.0, 600.0),
            ChoiceMenuPlacement::Above {
                bottom_px: 208.0,
                height_max_px: 384.0,
            }
        );
        assert_eq!(
            ChoiceMenuPlacement::new(100.0, 144.0, 600.0),
            ChoiceMenuPlacement::Below {
                top_px: 152.0,
                height_max_px: 440.0,
            }
        );
    }
}
