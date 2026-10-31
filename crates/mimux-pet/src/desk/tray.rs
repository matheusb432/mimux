use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
};

use ksni::{
    Icon, MenuItem,
    blocking::TrayMethods,
    menu::{CheckmarkItem, StandardItem},
};

use super::menu::{self, MenuAction, MenuSettings};
use crate::{
    paint::{Layout, Look},
    stage::Stage,
};

const ACTIONS_PENDING_MAX: usize = 8;

pub(super) struct Tray {
    actions: Receiver<MenuAction>,
    updates: SyncSender<MenuSettings>,
    settings: MenuSettings,
}

impl Tray {
    pub(super) fn start(look: Look, settings: MenuSettings) -> Self {
        let (actions_tx, actions) = mpsc::sync_channel(ACTIONS_PENDING_MAX);
        let (updates, pending_settings) = mpsc::sync_channel(1);
        if let Err(error) = thread::Builder::new()
            .name("clawd-tray".into())
            .spawn(move || {
                let item = TrayItem {
                    actions: actions_tx,
                    icon: icon(look),
                    settings,
                };
                item.run(pending_settings);
            })
        {
            eprintln!("could not start the Clawd tray: {error}");
        }
        Self {
            actions,
            updates,
            settings,
        }
    }

    pub(super) fn poll(&self) -> impl Iterator<Item = MenuAction> + '_ {
        self.actions.try_iter().take(ACTIONS_PENDING_MAX)
    }

    pub(super) fn sync(&mut self, settings: MenuSettings) {
        if settings != self.settings && self.updates.try_send(settings).is_ok() {
            self.settings = settings;
        }
    }
}

struct TrayItem {
    actions: SyncSender<MenuAction>,
    icon: Icon,
    settings: MenuSettings,
}

impl TrayItem {
    fn run(self, pending_settings: Receiver<MenuSettings>) {
        let handle = match self.assume_sni_available(true).spawn() {
            Ok(handle) => handle,
            Err(error) => {
                eprintln!("Clawd tray unavailable: {error}");
                return;
            }
        };
        for settings in pending_settings {
            handle.update(|item| item.settings = settings);
        }
        handle.shutdown().wait();
    }
}

impl ksni::Tray for TrayItem {
    fn id(&self) -> String {
        "mimux-pet".into()
    }

    fn title(&self) -> String {
        "Clawd".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![self.icon.clone()]
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.actions.try_send(MenuAction::SetPetVisible(true));
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        menu_groups(&self.settings.groups(&[]))
    }
}

fn menu_groups(groups: &[Vec<menu::MenuItem>]) -> Vec<MenuItem<TrayItem>> {
    let mut items = Vec::new();
    for group in groups {
        if !items.is_empty() {
            items.push(MenuItem::Separator);
        }
        items.extend(group.iter().filter_map(menu_item));
    }
    items
}

fn menu_item(item: &menu::MenuItem) -> Option<MenuItem<TrayItem>> {
    Some(match item {
        menu::MenuItem::Action { action, label } => StandardItem {
            label: (*label).into(),
            activate: send(action.clone()),
            ..StandardItem::default()
        }
        .into(),
        menu::MenuItem::Switch {
            action,
            label,
            is_on,
        } => CheckmarkItem {
            label: (*label).into(),
            checked: *is_on,
            activate: send(action.clone()),
            ..CheckmarkItem::default()
        }
        .into(),
        // The tray lists no sessions: it has no click time to hand mimux-gui.
        menu::MenuItem::Session(_) => return None,
    })
}

fn send(action: MenuAction) -> Box<dyn Fn(&mut TrayItem) + Send + 'static> {
    Box::new(move |tray: &mut TrayItem| {
        let _ = tray.actions.try_send(action.clone());
    })
}

fn icon(look: Look) -> Icon {
    let canvas = Stage::new(Layout::new(64, 64), look, 0).paint();
    let argb = canvas
        .bytes()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|rgba| [rgba[3], rgba[0], rgba[1], rgba[2]])
        .collect();
    Icon {
        width: 64,
        height: 64,
        data: argb,
    }
}
