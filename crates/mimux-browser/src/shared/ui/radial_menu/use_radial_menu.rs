use leptos::prelude::*;

use super::{
    RadialMenuAction, RadialMenuGraph, RadialMenuItem, RadialMenuItemTarget, RadialMenuKey,
    RadialMenuWheel,
};

fn next_navigation_path(
    graph: &RadialMenuGraph,
    requested_path: &[RadialMenuKey],
    menu_key: &RadialMenuKey,
) -> Option<Vec<RadialMenuKey>> {
    let resolved_path = resolve_navigation_path(graph, requested_path);
    let current_wheel = current_wheel(graph, &resolved_path)?;
    let is_target = current_wheel.items.iter().any(
        |item| matches!(&item.target, RadialMenuItemTarget::Menu(target) if target == menu_key),
    );
    let would_repeat = menu_key == &graph.root_wheel_key || resolved_path.contains(menu_key);
    (is_target && !would_repeat && resolved_path.len() < graph.wheels.len())
        .then_some(resolved_path)
}

#[derive(Clone, Copy)]
pub struct RadialMenuState {
    graph: Signal<Option<RadialMenuGraph>>,
    open: RwSignal<bool>,
    navigation_path: RwSignal<Vec<RadialMenuKey>>,
}

pub fn use_radial_menu(graph: Signal<Option<RadialMenuGraph>>) -> RadialMenuState {
    RadialMenuState {
        graph,
        open: RwSignal::new(false),
        navigation_path: RwSignal::new(Vec::new()),
    }
}

impl RadialMenuState {
    pub fn open(self) {
        self.navigation_path.set(Vec::new());
        self.open.set(true);
    }

    pub(crate) fn open_signal(self) -> RwSignal<bool> {
        self.open
    }

    pub(super) fn is_open_untracked(self) -> bool {
        self.open.get_untracked()
    }

    pub(super) fn current_wheel(self) -> Option<RadialMenuWheel> {
        let requested_path = self.navigation_path.get();
        self.graph.with(|graph| {
            graph
                .as_ref()
                .and_then(|graph| current_wheel(graph, &requested_path))
                .cloned()
        })
    }

    fn current_wheel_untracked(self) -> Option<RadialMenuWheel> {
        let requested_path = self.navigation_path.get_untracked();
        self.graph.with_untracked(|graph| {
            graph
                .as_ref()
                .and_then(|graph| current_wheel(graph, &requested_path))
                .cloned()
        })
    }

    pub(crate) fn has_items(self) -> bool {
        self.current_wheel()
            .is_some_and(|wheel| !wheel.items.is_empty())
    }

    pub(super) fn current_wheel_label(self) -> Option<String> {
        self.current_wheel().map(|wheel| wheel.label)
    }

    pub(super) fn current_wheel_icon(self) -> Option<icondata::Icon> {
        self.current_wheel().map(|wheel| wheel.icon)
    }

    pub(super) fn is_nested(self) -> bool {
        let requested_path = self.navigation_path.get();
        self.graph.with(|graph| {
            graph
                .as_ref()
                .is_some_and(|graph| !resolve_navigation_path(graph, &requested_path).is_empty())
        })
    }

    pub(super) fn back_or_toggle(self) {
        if !self.open.get_untracked() {
            self.open();
            return;
        }

        let requested_path = self.navigation_path.get_untracked();
        let mut resolved_path = self.graph.with_untracked(|graph| {
            graph
                .as_ref()
                .map(|graph| resolve_navigation_path(graph, &requested_path))
                .unwrap_or_default()
        });
        if resolved_path.pop().is_some() {
            self.navigation_path.set(resolved_path);
        } else {
            self.close();
        }
    }

    pub(super) fn activate(self, item: &RadialMenuItem) -> bool {
        if !self.open.get_untracked() {
            return false;
        }
        let Some(target) = self.current_wheel_untracked().and_then(|wheel| {
            wheel
                .items
                .iter()
                .find(|candidate| candidate.key == item.key)
                .map(|candidate| candidate.target.clone())
        }) else {
            return false;
        };

        match target {
            RadialMenuItemTarget::Menu(menu_key) => self.navigate_to(menu_key),
            RadialMenuItemTarget::Action(action) => self.activate_action(&action),
        }
    }

    fn activate_action(self, action: &RadialMenuAction) -> bool {
        if !action.is_available() || !action.activate() {
            return false;
        }
        self.close();
        true
    }

    fn navigate_to(self, menu_key: RadialMenuKey) -> bool {
        let requested_path = self.navigation_path.get_untracked();
        let Some(mut resolved_path) = self.graph.with_untracked(|graph| {
            let graph = graph.as_ref()?;
            next_navigation_path(graph, &requested_path, &menu_key)
        }) else {
            return false;
        };
        resolved_path.push(menu_key);
        self.navigation_path.set(resolved_path);
        true
    }

    fn close(self) {
        self.open.set(false);
        self.navigation_path.set(Vec::new());
    }
}

fn current_wheel<'graph>(
    graph: &'graph RadialMenuGraph,
    requested_path: &[RadialMenuKey],
) -> Option<&'graph RadialMenuWheel> {
    let resolved_path = resolve_navigation_path(graph, requested_path);
    resolved_path
        .last()
        .and_then(|key| graph.wheel(key))
        .or_else(|| graph.root_wheel())
}

fn resolve_navigation_path(
    graph: &RadialMenuGraph,
    requested_path: &[RadialMenuKey],
) -> Vec<RadialMenuKey> {
    let Some(mut current_wheel) = graph.root_wheel() else {
        return Vec::new();
    };
    let mut resolved_path = Vec::with_capacity(requested_path.len().min(graph.wheels.len()));
    for target_key in requested_path.iter().take(graph.wheels.len()) {
        let repeats_wheel =
            target_key == &graph.root_wheel_key || resolved_path.contains(target_key);
        let is_target = current_wheel.items.iter().any(|item| {
            matches!(&item.target, RadialMenuItemTarget::Menu(menu_key) if menu_key == target_key)
        });
        let Some(next_wheel) = (!repeats_wheel && is_target)
            .then(|| graph.wheel(target_key))
            .flatten()
        else {
            break;
        };
        resolved_path.push(target_key.clone());
        current_wheel = next_wheel;
    }
    resolved_path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selecting_action(selected: RwSignal<Option<String>>) -> RadialMenuAction {
        RadialMenuAction::new(
            || true,
            move || {
                selected.set(Some("run".to_owned()));
                true
            },
        )
    }

    fn rejecting_action(
        available: RwSignal<bool>,
        activation_attempts: RwSignal<usize>,
    ) -> RadialMenuAction {
        RadialMenuAction::new(
            move || available.get(),
            move || {
                activation_attempts.update(|attempts| *attempts += 1);
                false
            },
        )
    }
    use crate::shared::ui::radial_menu::{
        RadialMenuAction, RadialMenuItem, RadialMenuItems, RadialMenuWheel,
    };

    fn inert_action() -> RadialMenuAction {
        RadialMenuAction::new(|| true, || true)
    }

    fn graph(root_label: &str, action: RadialMenuAction) -> RadialMenuGraph {
        let root_items = RadialMenuItems::try_new(vec![RadialMenuItem::menu(
            "tools",
            "Tools",
            icondata::LuWrench,
            "tools",
        )])
        .unwrap();
        let tools_items = RadialMenuItems::try_new(vec![RadialMenuItem::action(
            "run",
            "Run",
            icondata::LuPlay,
            action,
        )])
        .unwrap();
        RadialMenuGraph::try_new(
            "root",
            vec![
                RadialMenuWheel::new("root", root_label, icondata::LuCommand, root_items),
                RadialMenuWheel::new("tools", "Tools", icondata::LuWrench, tools_items),
            ],
        )
        .unwrap()
    }

    #[test]
    fn navigation_enters_wheels_and_executes_leaf_callbacks() {
        Owner::new().with(|| {
            let selected = RwSignal::new(None::<String>);
            let action = selecting_action(selected);
            let state = use_radial_menu(RwSignal::new(Some(graph("Root", action))).into());
            state.open();

            let menu_item = state.current_wheel().unwrap().items.0[0].clone();
            assert!(state.activate(&menu_item));
            assert!(state.is_nested());
            assert_eq!(state.current_wheel_label().as_deref(), Some("Tools"));

            let action_item = state.current_wheel().unwrap().items.0[0].clone();
            assert!(state.activate(&action_item));
            assert_eq!(selected.get_untracked().as_deref(), Some("run"));
            assert!(!state.is_open_untracked());
            assert!(!state.is_nested());
        });
    }

    #[test]
    fn rejected_or_unavailable_actions_leave_the_wheel_open() {
        Owner::new().with(|| {
            let available = RwSignal::new(false);
            let activation_attempts = RwSignal::new(0);
            let action = rejecting_action(available, activation_attempts);
            let state = use_radial_menu(RwSignal::new(Some(graph("Root", action))).into());
            state.open();
            let menu_item = state.current_wheel().unwrap().items.0[0].clone();
            state.activate(&menu_item);
            let action_item = state.current_wheel().unwrap().items.0[0].clone();

            assert!(!state.activate(&action_item));
            assert_eq!(activation_attempts.get_untracked(), 0);

            available.set(true);
            assert!(!state.activate(&action_item));
            assert_eq!(activation_attempts.get_untracked(), 1);
            assert!(state.is_open_untracked());
            assert!(state.is_nested());
        });
    }

    #[test]
    fn dynamic_graphs_discard_stale_navigation_paths() {
        Owner::new().with(|| {
            let graph_signal = RwSignal::new(Some(graph("First root", inert_action())));
            let state = use_radial_menu(graph_signal.into());
            state.open();
            let menu_item = state.current_wheel().unwrap().items.0[0].clone();
            state.activate(&menu_item);

            let replacement_items = RadialMenuItems::try_new(vec![RadialMenuItem::action(
                "other",
                "Other",
                icondata::LuCircle,
                inert_action(),
            )])
            .unwrap();
            graph_signal.set(Some(
                RadialMenuGraph::try_new(
                    "replacement",
                    vec![RadialMenuWheel::new(
                        "replacement",
                        "Replacement root",
                        icondata::LuCommand,
                        replacement_items,
                    )],
                )
                .unwrap(),
            ));

            assert_eq!(
                state.current_wheel_label().as_deref(),
                Some("Replacement root")
            );
            assert!(!state.is_nested());
        });
    }
}
