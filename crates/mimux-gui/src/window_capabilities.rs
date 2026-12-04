//! What a window offers around its terminals. The window shell, the session window's chrome, and
//! the launch read a window's [`WindowCapabilities`] rather than asking which window they serve,
//! so offering a feature in another window means setting its flag there.

use crate::window_shell::side_panel::SidePanel;

/// How a window lays its tab row and header out around its terminal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowLayout {
    /// A header with the profile selector, and the tab row below it, across the window's top
    /// edge.
    TopBar,
    /// A tab row along the window's bottom edge, with no header or frame, for a window a shell
    /// extension docks.
    BottomTabs,
    /// A header bar naming the window's one conversation, with no tab row.
    ConversationHeader,
}

/// What a window offers around its terminals.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag turns one independent feature on, which is what the type describes"
)]
pub struct WindowCapabilities {
    pub layout: WindowLayout,
    /// The window shows the selected profile's saved tabs, which its palette edits and its tab
    /// row reorders; otherwise it keeps sessions of its own, and closing its picker may leave no
    /// session tab.
    pub profile_tabs: bool,
    /// The Agents sidebar, its Resume confirmation, and remembering both between launches.
    pub agents_panel: bool,
    /// The Settings tab, which Ghostty's `open_config` opens; a window without one opens its
    /// Appearance panel instead.
    pub settings_tab: bool,
    /// The pwf task picker.
    pub task_picker: bool,
    /// The card that edits profiles and projects.
    pub catalog_editor: bool,
    /// Ctrl+hover path marks, Ctrl+click, and the file viewer card with its folder tree.
    pub path_peeks: bool,
    /// The session palette and closing tabs from the keyboard.
    pub session_palette: bool,
    /// The quake's session list, which the new-tab button and the palette keys toggle.
    pub session_list: bool,
    /// Local shell tabs, which the lost-server panel and the new-tab key open while the server
    /// does not answer.
    pub local_shell: bool,
    /// The needs-you strip by the tab row, its sheet of agents and apps' items to answer, and the
    /// jump to the agent that waited longest.
    pub agents_inbox: bool,
    /// Wake on the Hosts page and on the card of a tab whose host does not answer, which the
    /// window's desktop or quake task runs.
    pub host_wakes: bool,
}

impl WindowCapabilities {
    /// The session window.
    pub const MAIN: Self = Self {
        layout: WindowLayout::TopBar,
        profile_tabs: true,
        agents_panel: true,
        settings_tab: true,
        task_picker: true,
        catalog_editor: true,
        path_peeks: true,
        session_palette: true,
        session_list: false,
        local_shell: false,
        agents_inbox: false,
        host_wakes: true,
    };

    /// The quake window, which keeps its own sessions.
    pub const QUAKE: Self = Self {
        layout: WindowLayout::BottomTabs,
        profile_tabs: false,
        agents_panel: false,
        settings_tab: false,
        task_picker: false,
        catalog_editor: true,
        path_peeks: true,
        session_palette: true,
        session_list: true,
        local_shell: true,
        agents_inbox: true,
        host_wakes: true,
    };

    /// The Ask window, which shows one conversation at a time.
    pub const ASK: Self = Self {
        layout: WindowLayout::ConversationHeader,
        profile_tabs: false,
        agents_panel: false,
        settings_tab: false,
        task_picker: false,
        catalog_editor: false,
        path_peeks: false,
        session_palette: false,
        session_list: false,
        local_shell: false,
        agents_inbox: false,
        host_wakes: false,
    };

    /// The side panels the window offers.
    #[must_use]
    pub const fn side_panels(self) -> &'static [SidePanel] {
        if self.agents_panel {
            &[
                SidePanel::Agents,
                SidePanel::Branches,
                SidePanel::Appearance,
            ]
        } else {
            &[SidePanel::Appearance]
        }
    }

    /// Whether the window keeps its sessions itself rather than showing a profile's tabs.
    #[must_use]
    pub const fn keeps_own_sessions(self) -> bool {
        !self.profile_tabs
    }
}
