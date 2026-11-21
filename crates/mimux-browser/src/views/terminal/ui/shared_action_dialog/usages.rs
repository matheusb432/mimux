use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    TerminalActionId, TerminalActionPlacements,
    terminal_controls::{TerminalControlTarget, TerminalControls},
};

use crate::{
    shared::ui::{
        button::{Button, ButtonSize},
        loading_ping::LoadingPing,
        lucide_icon::LucideIcon,
    },
    views::terminal::{
        terminal_actions::api::query::{
            invalidate_terminal_action_placement_query, use_get_terminal_action_placements,
        },
        terminal_layouts::controls::api::use_controls,
    },
};

#[component]
pub(super) fn ActionUsages(action_id: TerminalActionId) -> impl IntoView {
    let i18n = use_i18n();
    let resource = use_get_terminal_action_placements(action_id);
    let controls = use_controls();
    let usages = Signal::derive(move || {
        let placements = resource.get()?;
        let arrangements = controls.get()?;
        Some(placements.and_then(|placements| {
            let arrangements = arrangements?;
            Ok(collect_usages(
                &placements,
                arrangements.catalog(),
                action_id,
                i18n.get_locale(),
            ))
        }))
    });
    view! {
        <details class="terminal-action-usages">
            <summary>
                {move || match usages.get() {
                    Some(Ok(usages)) if usages.is_empty() => {
                        t_string!(i18n, shared_actions.unused).to_owned()
                    }
                    Some(Ok(usages)) => {
                        td_string!(
                            i18n.get_locale(), shared_actions.usage_count, count = usages.len()
                        )
                    }
                    Some(Err(_)) => {
                        t_string!(i18n, shared_actions.placements_load_failed).to_owned()
                    }
                    None => String::new(),
                }}
                <LoadingPing
                    active=Signal::derive(move || usages.get().is_none())
                    label=t_string!(i18n, shared_actions.loading_placements)
                />
            </summary>
            {move || {
                usages
                    .get()
                    .map(|result| match result {
                        Ok(usages) => {
                            view! {
                                <ul>
                                    {usages
                                        .into_iter()
                                        .map(|(icon, kind, title)| {
                                            view! {
                                                <li>
                                                    <LucideIcon icon size=16 />
                                                    <span>{kind}</span>
                                                    <strong>{title}</strong>
                                                </li>
                                            }
                                        })
                                        .collect_view()}
                                </ul>
                            }
                                .into_any()
                        }
                        Err(_) => {
                            view! {
                                <Button
                                    size=ButtonSize::Compact
                                    on_click=Callback::new(move |()| {
                                        invalidate_terminal_action_placement_query(action_id);
                                        controls.refetch();
                                    })
                                >
                                    {t_string!(i18n, common.retry)}
                                </Button>
                            }
                                .into_any()
                        }
                    })
            }}
        </details>
    }
}

fn collect_usages(
    placements: &TerminalActionPlacements,
    arrangements: &[TerminalControls],
    action_id: TerminalActionId,
    locale: Locale,
) -> Vec<(icondata::Icon, &'static str, String)> {
    let menus = placements
        .menu_options()
        .iter()
        .filter(|menu| {
            placements
                .placement()
                .command_palette_menu_ids()
                .contains(&menu.menu_id())
        })
        .map(|menu| {
            (
                icondata::LuCommand,
                td_string!(locale, shared_actions.command_palette),
                menu.label().to_string(),
            )
        });
    let keybars = placements
        .keybar_options()
        .iter()
        .filter(|keybar| placements.placement().keybar_ids().contains(&keybar.id()))
        .map(|keybar| {
            (
                icondata::LuKeyboard,
                td_string!(locale, shared_actions.keybar),
                keybar.title().to_string(),
            )
        });
    let floating = arrangements
        .iter()
        .filter(|controls| {
            [false, true].into_iter().any(|shown| {
                controls
                    .variants()
                    .variant(shown)
                    .contains(TerminalControlTarget::Action(action_id))
            })
        })
        .map(|controls| {
            (
                icondata::LuMove,
                td_string!(locale, floating_controls.title),
                controls.title().to_string(),
            )
        });

    menus.chain(keybars).chain(floating).collect()
}
