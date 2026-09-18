use leptos::prelude::*;
use mimux_models::rgb_color::RgbColor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layout {
    Personal,
    Work,
}

impl Layout {
    pub(super) const ALL: [Self; 2] = [Self::Personal, Self::Work];

    pub(super) const fn title(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Work => "work",
        }
    }

    pub(super) const fn icon(self) -> icondata::Icon {
        match self {
            Self::Personal => icondata::LuFolderGit2,
            Self::Work => icondata::LuGitBranch,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Setup {
    Personal,
    Work,
}

impl Setup {
    pub(super) const ALL: [Self; 2] = [Self::Personal, Self::Work];
    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Personal => "Personal",
            Self::Work => "Work",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Section {
    Keybar,
    Menu,
}

impl Section {
    pub(super) const ALL: [Self; 2] = [Self::Keybar, Self::Menu];

    pub(super) const fn title(self) -> &'static str {
        match self {
            Self::Keybar => "Keybar",
            Self::Menu => "Menu",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum ActionId {
    Status,
    Tests,
    Codex,
    Files,
    Clear,
}

impl ActionId {
    pub(super) const ALL: [Self; 5] = [
        Self::Status,
        Self::Tests,
        Self::Codex,
        Self::Files,
        Self::Clear,
    ];

    pub(super) fn configuration(self) -> ActionConfiguration {
        let (label, command, icon) = match self {
            Self::Status => ("Git status", "git status --short", ActionIcon::Git),
            Self::Tests => ("Run tests", "just test", ActionIcon::Tests),
            Self::Codex => ("Open Codex", "codex", ActionIcon::Terminal),
            Self::Files => ("List files", "ls -la", ActionIcon::Folder),
            Self::Clear => ("Clear screen", "clear", ActionIcon::Terminal),
        };
        ActionConfiguration {
            label: label.to_owned(),
            command: command.to_owned(),
            icon,
            color: RgbColor::from_rgb(244, 119, 0),
        }
    }

    pub(super) fn trigger_id(self) -> String {
        format!("layout-story-action-{self:?}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ActionIcon {
    Git,
    Tests,
    Terminal,
    Folder,
}

impl ActionIcon {
    pub(super) const ALL: [Self; 4] = [Self::Git, Self::Tests, Self::Terminal, Self::Folder];

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Git => "Git branch",
            Self::Tests => "Test tube",
            Self::Terminal => "Terminal",
            Self::Folder => "Folder",
        }
    }

    pub(super) const fn icon(self) -> icondata::Icon {
        match self {
            Self::Git => icondata::LuGitBranch,
            Self::Tests => icondata::LuFlaskConical,
            Self::Terminal => icondata::LuSquareTerminal,
            Self::Folder => icondata::LuFolder,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ActionConfiguration {
    pub(super) label: String,
    pub(super) command: String,
    pub(super) icon: ActionIcon,
    pub(super) color: RgbColor,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Arrangement {
    current: Vec<ActionId>,
    saved: Vec<ActionId>,
}

impl Arrangement {
    fn new(actions: &[ActionId]) -> Self {
        Self {
            current: actions.to_vec(),
            saved: actions.to_vec(),
        }
    }

    pub(super) fn actions(&self) -> Vec<ActionId> {
        self.current.clone()
    }

    pub(super) fn dirty(&self) -> bool {
        self.current != self.saved
    }

    pub(super) fn contains(&self, id: ActionId) -> bool {
        self.current.contains(&id)
    }

    pub(super) fn add(&mut self, id: ActionId) {
        if !self.current.contains(&id) {
            self.current.push(id);
        }
    }

    pub(super) fn remove(&mut self, id: ActionId) {
        self.current.retain(|current| *current != id);
    }

    pub(super) fn move_up(&mut self, id: ActionId) {
        if let Some(index) = self.current.iter().position(|current| *current == id)
            && let Some(previous) = index.checked_sub(1)
        {
            self.current.swap(index, previous);
        }
    }

    pub(super) fn move_down(&mut self, id: ActionId) {
        if let Some(index) = self.current.iter().position(|current| *current == id)
            && index + 1 < self.current.len()
        {
            self.current.swap(index, index + 1);
        }
    }

    pub(super) fn save(&mut self) {
        self.saved.clone_from(&self.current);
    }
}

#[derive(Clone, Copy)]
pub(super) struct Workspace {
    pub(super) selected: RwSignal<Layout>,
    pub(super) default: RwSignal<Layout>,
    pub(super) section: RwSignal<Section>,
    pub(super) submenu: RwSignal<bool>,
    pub(super) reorder: RwSignal<bool>,
    pub(super) status: RwSignal<String>,
    pub(super) save_error: RwSignal<Option<(Layout, Section)>>,
    actions: [RwSignal<ActionConfiguration>; 5],
    arrangements: [(Setup, Section, bool, RwSignal<Arrangement>); 6],
    assignments: [RwSignal<Setup>; 4],
}

impl Workspace {
    pub(super) fn new(empty: bool) -> Self {
        use ActionId::{Codex, Files, Status, Tests};
        let arrangements = [
            (
                Setup::Personal,
                Section::Keybar,
                false,
                vec![Codex, Tests, Status, Files],
            ),
            (Setup::Work, Section::Keybar, false, vec![Status, Tests]),
            (Setup::Personal, Section::Menu, false, vec![Status, Files]),
            (Setup::Work, Section::Menu, false, vec![Status, Codex]),
            (Setup::Personal, Section::Menu, true, vec![Tests, Codex]),
            (Setup::Work, Section::Menu, true, vec![Tests]),
        ]
        .map(|(layout, section, submenu, actions)| {
            let actions = if empty && layout == Setup::Personal && section == Section::Keybar {
                Vec::new()
            } else {
                actions
            };
            (
                layout,
                section,
                submenu,
                RwSignal::new(Arrangement::new(&actions)),
            )
        });
        Self {
            selected: RwSignal::new(Layout::Personal),
            default: RwSignal::new(Layout::Personal),
            section: RwSignal::new(Section::Keybar),
            submenu: RwSignal::new(false),
            reorder: RwSignal::new(false),
            status: RwSignal::new(String::new()),
            save_error: RwSignal::new(None),
            actions: ActionId::ALL.map(|id| RwSignal::new(id.configuration())),
            arrangements,
            assignments: [Setup::Personal, Setup::Personal, Setup::Work, Setup::Work]
                .map(RwSignal::new),
        }
    }

    pub(super) fn action(self, id: ActionId) -> RwSignal<ActionConfiguration> {
        let [status, tests, codex, files, clear] = self.actions;
        match id {
            ActionId::Status => status,
            ActionId::Tests => tests,
            ActionId::Codex => codex,
            ActionId::Files => files,
            ActionId::Clear => clear,
        }
    }

    pub(super) fn arrangement(
        self,
        layout: Setup,
        section: Section,
        submenu: bool,
    ) -> RwSignal<Arrangement> {
        let [
            personal_keys,
            work_keys,
            personal_menu,
            work_menu,
            personal_child,
            work_child,
        ] = self.arrangements;
        match (layout, section, submenu) {
            (Setup::Personal, Section::Keybar, _) => personal_keys.3,
            (Setup::Work, Section::Keybar, _) => work_keys.3,
            (Setup::Personal, Section::Menu, false) => personal_menu.3,
            (Setup::Work, Section::Menu, false) => work_menu.3,
            (Setup::Personal, Section::Menu, true) => personal_child.3,
            (Setup::Work, Section::Menu, true) => work_child.3,
        }
    }

    pub(super) fn assignment(self, layout: Layout, section: Section) -> RwSignal<Setup> {
        let [personal_keys, personal_menu, work_keys, work_menu] = self.assignments;
        match (layout, section) {
            (Layout::Personal, Section::Keybar) => personal_keys,
            (Layout::Personal, Section::Menu) => personal_menu,
            (Layout::Work, Section::Keybar) => work_keys,
            (Layout::Work, Section::Menu) => work_menu,
        }
    }

    pub(super) fn setup(self, layout: Layout, section: Section) -> Setup {
        self.assignment(layout, section).get()
    }

    pub(super) fn dirty(self, section: Section) -> bool {
        self.arrangement(self.setup(self.selected.get(), section), section, false)
            .with(Arrangement::dirty)
            || (section == Section::Menu
                && self
                    .arrangement(self.setup(self.selected.get(), section), section, true)
                    .with(Arrangement::dirty))
    }

    pub(super) fn save(self, layout: Layout, section: Section, setup: Setup) {
        self.arrangement(setup, section, false)
            .update(Arrangement::save);
        if section == Section::Menu {
            self.arrangement(setup, section, true)
                .update(Arrangement::save);
        }
        if self.save_error.get_untracked() == Some((layout, section)) {
            self.save_error.set(None);
        }
        self.status
            .set(format!("{} saved for {}.", section.title(), layout.title()));
    }

    pub(super) fn usages(self, id: ActionId) -> Vec<String> {
        self.arrangements
            .into_iter()
            .filter(|(_, _, _, draft)| draft.with(|draft| draft.saved.contains(&id)))
            .map(|(layout, section, submenu, _)| {
                format!(
                    "{} / {}{}",
                    layout.name(),
                    section.title(),
                    if submenu { " / Development" } else { "" }
                )
            })
            .collect()
    }
}
