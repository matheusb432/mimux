//! Claude Code and Codex agents on this computer and its configured hosts: their feed, which marks
//! sessions, lights the rail's attention dot, and counts the agents waiting on their owner on the
//! app's icon badge, and their rows with answers and Claude and Codex
//! usage, which the Details screen lists, after the MUX-0312 and MUX-0325 picks.

pub(crate) mod activity_since;
pub(crate) mod agent_labels;
pub(crate) mod agent_list;
pub(crate) mod agent_resume_dialog;
pub(crate) mod agent_row;
pub(crate) mod agent_thread_row;
pub(crate) mod agent_threads;
pub(crate) mod agents_app_badge;
pub(crate) mod agents_feed;
mod api;
pub(crate) mod closed_thread_search;
mod harness_mark;
pub(crate) mod resume_confirmation;
pub(crate) mod thread_review;
mod usage_feed;
pub(crate) mod usage_strip;
