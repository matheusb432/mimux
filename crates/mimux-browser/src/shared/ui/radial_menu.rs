#[path = "radial_menu/use_radial_menu.rs"]
pub mod use_radial_menu;

use std::{fmt, sync::Arc, time::Duration};

use leptos::{
    html,
    leptos_dom::helpers::{TimeoutHandle, set_timeout_with_handle},
    prelude::*,
};
use mimux_models::rgb_color::RgbColor;
use thiserror::Error;

use self::use_radial_menu::RadialMenuState;
use super::{lucide_icon::LucideIcon, reduced_motion::prefers_reduced_motion};

pub const RADIAL_MENU_ITEMS_MAX: usize = 6;
const RADIAL_MENU_EXIT_DURATION_MILLISECONDS: u64 = 440;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) struct RadialMenuKey(String);

impl RadialMenuKey {
    fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
}

impl fmt::Display for RadialMenuKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

#[derive(Clone)]
pub struct RadialMenuAction {
    is_available: Arc<dyn Fn() -> bool + Send + Sync>,
    on_activate: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl fmt::Debug for RadialMenuAction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RadialMenuAction")
            .finish_non_exhaustive()
    }
}

impl RadialMenuAction {
    #[must_use]
    pub fn new(
        is_available: impl Fn() -> bool + Send + Sync + 'static,
        on_activate: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            is_available: Arc::new(is_available),
            on_activate: Arc::new(on_activate),
        }
    }

    #[must_use]
    pub fn is_available(&self) -> bool {
        (self.is_available)()
    }

    #[must_use]
    pub fn activate(&self) -> bool {
        (self.on_activate)()
    }
}

#[derive(Clone, Debug)]
pub(super) enum RadialMenuItemTarget {
    Action(RadialMenuAction),
    Menu(RadialMenuKey),
}

#[derive(Clone, Debug)]
pub struct RadialMenuItem {
    key: RadialMenuKey,
    label: String,
    icon: icondata::Icon,
    color: Option<RgbColor>,
    target: RadialMenuItemTarget,
}

impl RadialMenuItem {
    #[must_use]
    pub const fn with_color(mut self, color: Option<RgbColor>) -> Self {
        self.color = color;
        self
    }

    #[must_use]
    pub fn action(
        key: impl Into<String>,
        label: impl Into<String>,
        icon: icondata::Icon,
        action: RadialMenuAction,
    ) -> Self {
        Self {
            key: RadialMenuKey::new(key),
            label: label.into(),
            icon,
            color: None,
            target: RadialMenuItemTarget::Action(action),
        }
    }

    #[must_use]
    pub fn menu(
        key: impl Into<String>,
        label: impl Into<String>,
        icon: icondata::Icon,
        menu_key: impl Into<String>,
    ) -> Self {
        Self {
            key: RadialMenuKey::new(key),
            label: label.into(),
            icon,
            color: None,
            target: RadialMenuItemTarget::Menu(RadialMenuKey::new(menu_key)),
        }
    }
}

#[derive(Clone, Debug)]
pub struct RadialMenuItems(Vec<RadialMenuItem>);

impl RadialMenuItems {
    pub fn try_new(items: Vec<RadialMenuItem>) -> Result<Self, RadialMenuItemsError> {
        if items.len() > RADIAL_MENU_ITEMS_MAX {
            return Err(RadialMenuItemsError::TooMany {
                count: items.len(),
                maximum: RADIAL_MENU_ITEMS_MAX,
            });
        }
        let mut keys = std::collections::HashSet::with_capacity(items.len());
        if let Some(duplicate) = items.iter().find(|item| !keys.insert(item.key.clone())) {
            return Err(RadialMenuItemsError::DuplicateKey {
                key: duplicate.key.to_string(),
            });
        }

        Ok(Self(items))
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn iter(&self) -> impl Iterator<Item = &RadialMenuItem> {
        self.0.iter()
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum RadialMenuItemsError {
    #[error("radial menu has {count} items; the Orbit layout supports at most {maximum}")]
    TooMany { count: usize, maximum: usize },
    #[error("radial menu item key is duplicated: {key}")]
    DuplicateKey { key: String },
}

#[derive(Clone, Debug)]
pub struct RadialMenuWheel {
    key: RadialMenuKey,
    label: String,
    icon: icondata::Icon,
    items: RadialMenuItems,
}

impl RadialMenuWheel {
    #[must_use]
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        icon: icondata::Icon,
        items: RadialMenuItems,
    ) -> Self {
        Self {
            key: RadialMenuKey::new(key),
            label: label.into(),
            icon,
            items,
        }
    }
}

#[derive(Clone, Debug)]
pub struct RadialMenuGraph {
    root_wheel_key: RadialMenuKey,
    wheels: Vec<RadialMenuWheel>,
}

fn missing_target_key<'a>(
    wheel: &'a RadialMenuWheel,
    wheel_keys: &std::collections::HashSet<RadialMenuKey>,
) -> Option<&'a RadialMenuKey> {
    wheel.items.iter().find_map(|item| match &item.target {
        RadialMenuItemTarget::Menu(target_key) if !wheel_keys.contains(target_key) => {
            Some(target_key)
        }
        RadialMenuItemTarget::Action(_) | RadialMenuItemTarget::Menu(_) => None,
    })
}

fn missing_target<'a>(
    wheels: &'a [RadialMenuWheel],
    wheel_keys: &std::collections::HashSet<RadialMenuKey>,
) -> Option<(&'a RadialMenuKey, &'a RadialMenuKey)> {
    wheels.iter().find_map(|wheel| {
        missing_target_key(wheel, wheel_keys).map(|target_key| (&wheel.key, target_key))
    })
}

impl RadialMenuGraph {
    pub fn try_new(
        root_wheel_key: impl Into<String>,
        wheels: Vec<RadialMenuWheel>,
    ) -> Result<Self, RadialMenuGraphError> {
        let root_wheel_key = RadialMenuKey::new(root_wheel_key);
        if wheels.is_empty() {
            return Err(RadialMenuGraphError::Empty);
        }

        let mut wheel_keys = std::collections::HashSet::with_capacity(wheels.len());
        if let Some(duplicate) = wheels
            .iter()
            .find(|wheel| !wheel_keys.insert(wheel.key.clone()))
        {
            return Err(RadialMenuGraphError::DuplicateWheelKey {
                key: duplicate.key.to_string(),
            });
        }
        if let Some(empty) = wheels.iter().find(|wheel| wheel.items.is_empty()) {
            return Err(RadialMenuGraphError::EmptyWheel {
                key: empty.key.to_string(),
            });
        }
        if !wheel_keys.contains(&root_wheel_key) {
            return Err(RadialMenuGraphError::RootNotFound {
                key: root_wheel_key.to_string(),
            });
        }
        if let Some((source_key, target_key)) = missing_target(&wheels, &wheel_keys) {
            return Err(RadialMenuGraphError::TargetNotFound {
                source_key: source_key.to_string(),
                target_key: target_key.to_string(),
            });
        }

        Ok(Self {
            root_wheel_key,
            wheels,
        })
    }

    fn root_wheel(&self) -> Option<&RadialMenuWheel> {
        self.wheel(&self.root_wheel_key)
    }

    fn wheel(&self, key: &RadialMenuKey) -> Option<&RadialMenuWheel> {
        self.wheels.iter().find(|wheel| &wheel.key == key)
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum RadialMenuGraphError {
    #[error("radial menu graph cannot be empty")]
    Empty,
    #[error("radial menu wheel key is duplicated: {key}")]
    DuplicateWheelKey { key: String },
    #[error("radial menu wheel has no items: {key}")]
    EmptyWheel { key: String },
    #[error("radial menu root wheel does not exist: {key}")]
    RootNotFound { key: String },
    #[error("radial menu wheel {source_key} references unknown wheel {target_key}")]
    TargetNotFound {
        source_key: String,
        target_key: String,
    },
}

#[derive(Clone)]
pub struct RadialMenuLabels {
    pub actions: String,
    pub open: String,
    pub close: String,
    pub back: String,
    pub trigger: String,
}

#[derive(Clone, Copy)]
struct RadialMenuActionLayout {
    position: RadialMenuActionPosition,
    delay: RadialMenuRevealDelay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RadialMenuActionPosition {
    Top,
    TopRight,
    BottomRight,
    Bottom,
    BottomLeft,
    TopLeft,
}

impl RadialMenuActionPosition {
    #[inline]
    const fn as_class(self) -> &'static str {
        match self {
            Self::Top => "ui-radial-menu-position-top",
            Self::TopRight => "ui-radial-menu-position-top-right",
            Self::BottomRight => "ui-radial-menu-position-bottom-right",
            Self::Bottom => "ui-radial-menu-position-bottom",
            Self::BottomLeft => "ui-radial-menu-position-bottom-left",
            Self::TopLeft => "ui-radial-menu-position-top-left",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RadialMenuRevealDelay {
    Immediate,
    First,
    Second,
    Third,
    Fourth,
    Fifth,
}

impl RadialMenuRevealDelay {
    #[inline]
    const fn as_class(self) -> &'static str {
        match self {
            Self::Immediate => "",
            Self::First => "ui-radial-menu-delay-first",
            Self::Second => "ui-radial-menu-delay-second",
            Self::Third => "ui-radial-menu-delay-third",
            Self::Fourth => "ui-radial-menu-delay-fourth",
            Self::Fifth => "ui-radial-menu-delay-fifth",
        }
    }
}

const RADIAL_MENU_ACTION_POSITIONS: [RadialMenuActionPosition; RADIAL_MENU_ITEMS_MAX] = [
    RadialMenuActionPosition::Top,
    RadialMenuActionPosition::TopRight,
    RadialMenuActionPosition::BottomRight,
    RadialMenuActionPosition::Bottom,
    RadialMenuActionPosition::BottomLeft,
    RadialMenuActionPosition::TopLeft,
];
const RADIAL_MENU_REVEAL_DELAYS: [RadialMenuRevealDelay; RADIAL_MENU_ITEMS_MAX] = [
    RadialMenuRevealDelay::Immediate,
    RadialMenuRevealDelay::First,
    RadialMenuRevealDelay::Second,
    RadialMenuRevealDelay::Third,
    RadialMenuRevealDelay::Fourth,
    RadialMenuRevealDelay::Fifth,
];
const RADIAL_MENU_POSITION_INDICES_0: [usize; 0] = [];
const RADIAL_MENU_POSITION_INDICES_1: [usize; 1] = [0];
const RADIAL_MENU_POSITION_INDICES_2: [usize; 2] = [0, 3];
const RADIAL_MENU_POSITION_INDICES_3: [usize; 3] = [0, 2, 4];
const RADIAL_MENU_POSITION_INDICES_4: [usize; 4] = [0, 1, 3, 5];
const RADIAL_MENU_POSITION_INDICES_5: [usize; 5] = [0, 1, 2, 4, 5];
const RADIAL_MENU_POSITION_INDICES_6: [usize; 6] = [0, 1, 2, 3, 4, 5];

fn radial_menu_position_indices(item_count: usize) -> &'static [usize] {
    match item_count {
        0 => &RADIAL_MENU_POSITION_INDICES_0,
        1 => &RADIAL_MENU_POSITION_INDICES_1,
        2 => &RADIAL_MENU_POSITION_INDICES_2,
        3 => &RADIAL_MENU_POSITION_INDICES_3,
        4 => &RADIAL_MENU_POSITION_INDICES_4,
        5 => &RADIAL_MENU_POSITION_INDICES_5,
        _ => &RADIAL_MENU_POSITION_INDICES_6,
    }
}

#[component]
pub fn RadialMenu(
    state: RadialMenuState,
    labels: RadialMenuLabels,
    #[prop(into)] actions_id: String,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(default = true)] collapse_on_close: bool,
) -> impl IntoView {
    let open = state.open_signal();
    let expanded = Signal::derive(move || !collapse_on_close || open.get());
    let orbit_present = use_radial_menu_orbit_presence(open);
    let trigger_state = state;
    let actions_available_state = state;
    let current_wheel_state = state;
    let current_icon_state = state;
    let nested_state = state;
    let actions_available = Signal::derive(move || actions_available_state.has_items());
    let current_wheel_label = Signal::derive(move || current_wheel_state.current_wheel_label());
    let current_wheel_icon = Signal::derive(move || current_icon_state.current_wheel_icon());
    let nested = Signal::derive(move || nested_state.is_nested());
    let trigger_ref = NodeRef::<html::Button>::new();
    let on_toggle = Callback::new(move |()| {
        trigger_state.back_or_toggle();
        focus_radial_menu_trigger(trigger_ref);
    });
    let controls = actions_id.clone();
    let actions_label = labels.actions.clone();

    view! {
        <div
            class="ui-radial-menu"
            on:keydown=move |event| {
                if event.key() == "Escape" && state.is_open_untracked() {
                    event.prevent_default();
                    state.back_or_toggle();
                    focus_radial_menu_trigger(trigger_ref);
                }
            }
        >
            {move || {
                orbit_present
                    .get()
                    .then(|| {
                        view! {
                            <div class="ui-radial-menu-orbit-container">
                                <div class="relative aspect-square w-full">
                                    <div
                                        aria-hidden="true"
                                        class="ui-radial-menu-orbit"
                                        class:opacity-100=move || expanded.get()
                                        class:scale-100=move || expanded.get()
                                        class:opacity-0=move || !expanded.get()
                                        class:scale-50=move || !expanded.get()
                                        class=(
                                            "motion-safe:animate-radial-menu-orbit-in",
                                            move || expanded.get(),
                                        )
                                    ></div>
                                    <RadialMenuActions
                                        state
                                        open
                                        expanded
                                        actions_id=actions_id.clone()
                                        actions_label=actions_label.clone()
                                        trigger_ref
                                    />
                                </div>
                            </div>
                        }
                    })
            }}
            <div
                class="ui-radial-menu-trigger-container"
                style:transform=move || radial_menu_trigger_transform(expanded.get())
            >
                <RadialMenuTrigger
                    open
                    expanded
                    actions_available
                    current_wheel_label
                    current_wheel_icon
                    nested
                    controls
                    labels
                    on_toggle
                    node_ref=trigger_ref
                    test_id
                />
            </div>
        </div>
    }
}

fn use_radial_menu_orbit_presence(open: RwSignal<bool>) -> RwSignal<bool> {
    let orbit_present = RwSignal::new(open.get_untracked());
    let exit_timeout = StoredValue::<Option<TimeoutHandle>>::new(None);

    Effect::new(move |_| {
        if open.get() {
            clear_radial_menu_orbit_exit_timeout(exit_timeout);
            orbit_present.set(true);
        } else if orbit_present.get_untracked() {
            schedule_radial_menu_orbit_unmount(open, orbit_present, exit_timeout);
        }
    });
    on_cleanup(move || clear_radial_menu_orbit_exit_timeout(exit_timeout));

    orbit_present
}

fn schedule_radial_menu_orbit_unmount(
    open: RwSignal<bool>,
    orbit_present: RwSignal<bool>,
    exit_timeout: StoredValue<Option<TimeoutHandle>>,
) {
    clear_radial_menu_orbit_exit_timeout(exit_timeout);
    let duration = radial_menu_orbit_exit_duration(prefers_reduced_motion());
    if duration.is_zero() {
        orbit_present.set(false);
        return;
    }

    match set_timeout_with_handle(
        move || {
            exit_timeout.set_value(None);
            if !open.get_untracked() {
                orbit_present.set(false);
            }
        },
        duration,
    ) {
        Ok(handle) => exit_timeout.set_value(Some(handle)),
        Err(_) => orbit_present.set(false),
    }
}

fn clear_radial_menu_orbit_exit_timeout(exit_timeout: StoredValue<Option<TimeoutHandle>>) {
    if let Some(Some(handle)) = exit_timeout.try_get_value() {
        handle.clear();
        exit_timeout.set_value(None);
    }
}

fn radial_menu_orbit_exit_duration(reduced_motion: bool) -> Duration {
    if reduced_motion {
        Duration::ZERO
    } else {
        Duration::from_millis(RADIAL_MENU_EXIT_DURATION_MILLISECONDS)
    }
}

fn radial_menu_trigger_transform(open: bool) -> &'static str {
    if open {
        "translate3d(calc((5rem - var(--radial-menu-size)) / 2), calc((5rem - var(--radial-menu-size)) / 2), 0) scale(1)"
    } else {
        "translate3d(0, 0, 0) scale(0.55)"
    }
}

#[component]
fn RadialMenuActions(
    state: RadialMenuState,
    open: RwSignal<bool>,
    expanded: Signal<bool>,
    actions_id: String,
    actions_label: String,
    trigger_ref: NodeRef<html::Button>,
) -> impl IntoView {
    let items_state = state;
    view! {
        <div
            id=actions_id
            role="group"
            aria-label=actions_label
            aria-hidden=move || (!open.get()).to_string()
            class="absolute inset-0"
        >
            <For
                each=move || radial_menu_action_items(items_state)
                key=|(wheel_key, item, _)| (wheel_key.clone(), item.key.clone())
                children=move |(_, item, layout)| {
                    let available_action = match &item.target {
                        RadialMenuItemTarget::Action(action) => Some(action.clone()),
                        RadialMenuItemTarget::Menu(_) => None,
                    };
                    let available = Signal::derive(move || {
                        available_action.as_ref().is_none_or(RadialMenuAction::is_available)
                    });
                    let opens_menu = matches!(&item.target, RadialMenuItemTarget::Menu(_));
                    let action_item = item.clone();
                    let on_select = Callback::new(move |()| {
                        if state.activate(&action_item) {
                            focus_radial_menu_trigger(trigger_ref);
                        }
                    });
                    view! {
                        <div class=format!("absolute {}", layout.position.as_class())>
                            <RadialMenuReveal open expanded delay=layout.delay>
                                <RadialMenuActionButton
                                    label=item.label
                                    icon=item.icon
                                    color=item.color
                                    available
                                    opens_menu
                                    open
                                    on_select
                                />
                            </RadialMenuReveal>
                        </div>
                    }
                }
            />
        </div>
    }
}

fn radial_menu_action_items(
    state: RadialMenuState,
) -> Vec<(RadialMenuKey, RadialMenuItem, RadialMenuActionLayout)> {
    state
        .current_wheel()
        .map(|wheel| {
            let positions = radial_menu_position_indices(wheel.items.0.len());
            let wheel_key = wheel.key;
            wheel
                .items
                .0
                .into_iter()
                .enumerate()
                .map(|(index, item)| {
                    (
                        wheel_key.clone(),
                        item,
                        RadialMenuActionLayout {
                            position: RADIAL_MENU_ACTION_POSITIONS[positions[index]],
                            delay: RADIAL_MENU_REVEAL_DELAYS[index],
                        },
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

#[component]
fn RadialMenuActionButton(
    label: String,
    icon: icondata::Icon,
    color: Option<RgbColor>,
    available: Signal<bool>,
    opens_menu: bool,
    open: RwSignal<bool>,
    on_select: Callback<()>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            aria-label=label
            prop:disabled=move || !open.get() || !available.get()
            class="group ui-radial-menu-action-button"
            on:click=move |_| on_select.run(())
        >
            <span class="ui-radial-menu-action-surface">
                <LucideIcon icon color size=21 />
                {opens_menu
                    .then(|| {
                        view! {
                            <span class="ui-radial-menu-action-badge">
                                <LucideIcon icon=icondata::LuChevronRight size=12 />
                            </span>
                        }
                    })}
            </span>
        </button>
    }
}

#[component]
fn RadialMenuReveal(
    children: Children,
    open: RwSignal<bool>,
    expanded: Signal<bool>,
    delay: RadialMenuRevealDelay,
) -> impl IntoView {
    view! {
        <div
            class=format!("ui-radial-menu-reveal {}", delay.as_class())
            class:pointer-events-auto=move || open.get()
            class:opacity-100=move || expanded.get()
            class:scale-100=move || expanded.get()
            class:pointer-events-none=move || !open.get()
            class:opacity-0=move || !expanded.get()
            class:scale-50=move || !expanded.get()
            class:ui-radial-menu-reveal-open=move || expanded.get()
        >
            {children()}
        </div>
    }
}

#[component]
fn RadialMenuTrigger(
    open: RwSignal<bool>,
    expanded: Signal<bool>,
    actions_available: Signal<bool>,
    current_wheel_label: Signal<Option<String>>,
    current_wheel_icon: Signal<Option<icondata::Icon>>,
    nested: Signal<bool>,
    controls: String,
    labels: RadialMenuLabels,
    on_toggle: Callback<()>,
    node_ref: NodeRef<html::Button>,
    test_id: Option<String>,
) -> impl IntoView {
    let open_label = StoredValue::new(labels.open);
    let close_label = StoredValue::new(labels.close);
    let back_label = StoredValue::new(labels.back);
    let trigger_label = StoredValue::new(labels.trigger);

    view! {
        <button
            node_ref=node_ref
            type="button"
            data-testid=test_id
            aria-description=move || current_wheel_label.get()
            aria-label=move || {
                if !open.get() {
                    open_label.get_value()
                } else if nested.get() {
                    back_label.get_value()
                } else {
                    close_label.get_value()
                }
            }
            aria-controls=controls
            aria-expanded=move || open.get().to_string()
            prop:disabled=move || !open.get() && !actions_available.get()
            class="ui-radial-menu-trigger"
            on:click=move |_| on_toggle.run(())
        >
            <span
                class="ui-radial-menu-trigger-icon"
                style:transform=move || radial_menu_trigger_icon_transform(
                    expanded.get(),
                    nested.get(),
                )
            >
                {move || {
                    let icon = if nested.get() {
                        icondata::LuArrowLeft
                    } else if expanded.get() {
                        icondata::LuX
                    } else {
                        current_wheel_icon.get().unwrap_or(icondata::LuCommand)
                    };
                    view! { <LucideIcon icon size=23 /> }
                }}
            </span>
            <span
                class="ui-radial-menu-trigger-label"
                class:opacity-100=move || expanded.get()
                class:opacity-0=move || !expanded.get()
            >
                {move || {
                    if nested.get() {
                        back_label.get_value()
                    } else if expanded.get() {
                        close_label.get_value()
                    } else {
                        trigger_label.get_value()
                    }
                }}
            </span>
        </button>
    }
}

fn focus_radial_menu_trigger(trigger_ref: NodeRef<html::Button>) {
    if let Some(trigger) = trigger_ref.get() {
        let _ = trigger.focus();
    }
}

fn radial_menu_trigger_icon_transform(open: bool, nested: bool) -> &'static str {
    match (open, nested) {
        (false, _) => "translateY(0) scale(1.9) rotate(0deg)",
        (true, _) => "translateY(-0.5rem) scale(1) rotate(0deg)",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inert_action() -> RadialMenuAction {
        RadialMenuAction::new(|| true, || true)
    }

    fn action(key: &str) -> RadialMenuItem {
        RadialMenuItem::action(key, key, icondata::LuCircle, inert_action())
    }

    #[test]
    fn items_require_unique_keys_within_orbit_capacity() {
        assert_eq!(
            RadialMenuItems::try_new(vec![action("same"), action("same")]).err(),
            Some(RadialMenuItemsError::DuplicateKey { key: "same".into() })
        );

        let too_many = (0..=RADIAL_MENU_ITEMS_MAX)
            .map(|index| action(&index.to_string()))
            .collect();
        assert_eq!(
            RadialMenuItems::try_new(too_many).err(),
            Some(RadialMenuItemsError::TooMany {
                count: RADIAL_MENU_ITEMS_MAX + 1,
                maximum: RADIAL_MENU_ITEMS_MAX,
            })
        );
    }

    #[test]
    fn graph_requires_every_menu_target_to_exist() {
        let items = RadialMenuItems::try_new(vec![RadialMenuItem::menu(
            "missing",
            "Missing",
            icondata::LuFolder,
            "missing",
        )])
        .unwrap();

        assert_eq!(
            RadialMenuGraph::try_new(
                "root",
                vec![RadialMenuWheel::new(
                    "root",
                    "Root",
                    icondata::LuCommand,
                    items
                )],
            )
            .unwrap_err(),
            RadialMenuGraphError::TargetNotFound {
                source_key: "root".into(),
                target_key: "missing".into(),
            }
        );
    }

    #[test]
    fn sparse_wheels_distribute_items_around_the_orbit() {
        assert_eq!(
            radial_menu_position_indices(2)
                .iter()
                .map(|index| RADIAL_MENU_ACTION_POSITIONS[*index])
                .collect::<Vec<_>>(),
            vec![
                RadialMenuActionPosition::Top,
                RadialMenuActionPosition::Bottom,
            ]
        );
        assert_eq!(radial_menu_position_indices(6).len(), 6);
    }

    #[test]
    fn orbit_exit_delay_preserves_animation_unless_motion_is_reduced() {
        assert_eq!(
            radial_menu_orbit_exit_duration(false),
            std::time::Duration::from_millis(RADIAL_MENU_EXIT_DURATION_MILLISECONDS),
        );
        assert_eq!(
            radial_menu_orbit_exit_duration(true),
            std::time::Duration::ZERO,
        );
    }

    #[test]
    fn render_identity_includes_the_owning_wheel() {
        Owner::new().with(|| {
            let root_items = RadialMenuItems::try_new(vec![
                RadialMenuItem::menu("tools", "Tools", icondata::LuWrench, "tools"),
                action("shared"),
            ])
            .unwrap();
            let tools_items = RadialMenuItems::try_new(vec![action("shared")]).unwrap();
            let graph = RadialMenuGraph::try_new(
                "root",
                vec![
                    RadialMenuWheel::new("root", "Root", icondata::LuCommand, root_items),
                    RadialMenuWheel::new("tools", "Tools", icondata::LuWrench, tools_items),
                ],
            )
            .unwrap();
            let state = use_radial_menu::use_radial_menu(RwSignal::new(Some(graph)).into());
            state.open();

            let root_items = radial_menu_action_items(state);
            assert_eq!(root_items[1].0.to_string(), "root");
            let menu_item = state.current_wheel().unwrap().items.0[0].clone();
            assert!(state.activate(&menu_item));

            let nested_items = radial_menu_action_items(state);
            assert_eq!(nested_items[0].0.to_string(), "tools");
        });
    }
}
