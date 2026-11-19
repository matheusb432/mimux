//! The git module's branch state: each project's checkout as Home's Branches section shows it,
//! with pushing one branch or all of them to GitHub.

pub(crate) mod branch_rows;
mod branches_feed;
pub(crate) mod branches_section;
pub(crate) mod home_branches;
mod push;
