mod preview;
#[path = "../src/views/projects/project_icon_catalog.rs"]
mod project_icon_catalog;
#[allow(
    dead_code,
    unused_imports,
    reason = "the gallery renders a subset of the production shared components"
)]
#[path = "../src/shared"]
mod shared {
    pub(crate) mod browser_storage;
    pub(crate) mod error;
    pub(crate) mod field_errors;
    pub(crate) mod sequence;
    pub(crate) mod theme;
    pub(crate) mod toast;
    pub(crate) mod ui;
}
mod stories;
#[allow(
    dead_code,
    reason = "the gallery renders project activity and app components without their feeds"
)]
#[path = "../src/views"]
mod views {
    pub(crate) mod agents {
        pub(crate) mod activity_since;
        pub(crate) mod agent_labels;
        pub(crate) mod agent_row;
        pub(crate) mod agent_thread_row;
        pub(crate) mod agent_threads;
        mod harness_mark;
        pub(crate) mod resume_confirmation;
    }
    pub(crate) mod apps {
        pub(crate) mod app_frame_status;
        pub(crate) mod app_mark;
    }
    pub(crate) mod connections {
        pub(crate) mod connection_status;
        pub(crate) mod connection_status_mark;
        pub(crate) mod workspace_boxes;
        pub(crate) mod workspace_boxes_list;
    }
    pub(crate) mod details {
        pub(crate) mod app_item_row;
        pub(crate) mod details_app_buttons;
        pub(crate) mod details_labels;
        pub(crate) mod details_lifecycle;
        pub(crate) mod details_project;
    }
    pub(crate) mod git {
        pub(crate) mod branch_rows;
        pub(crate) mod branches_section;
    }
    pub(crate) mod tasks {
        pub(crate) mod task_lines;
        pub(crate) mod task_list;
    }
    pub(crate) mod terminal {
        pub(crate) mod ui {
            pub(crate) mod terminal_tabs {
                pub(crate) mod drawer_modes;
            }
        }
    }
}
mod tab_rail_multi_option;
mod xterm_preview;

fn main() {
    holt_book::run_book();
}
