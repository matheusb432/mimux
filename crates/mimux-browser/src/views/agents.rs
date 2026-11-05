//! Claude Code and Codex agents on this computer and its configured hosts: their feed, which marks
//! sessions and lights the rail's attention dot, and their rows with answers and Claude and Codex
//! usage, which the Details screen lists, after the MUX-0312 and MUX-0325 picks.

pub(crate) mod agent_labels;
pub(crate) mod agent_list;
pub(crate) mod agent_row;
pub(crate) mod agent_task_dialog;
pub(crate) mod agents_feed;
mod api;
mod harness_mark;
mod usage_feed;
pub(crate) mod usage_strip;
