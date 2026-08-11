//! Shared entities and value objects without runtime or I/O dependencies.

pub mod profiles;
pub mod project;
pub mod terminal;

pub use profiles::{
    Profile, ProfileError, ProfileName, ProfileNameError, ProfileProject, Profiles, ProfilesError,
    ProjectAppearance, ProjectIcon, ProjectIconError, ProjectMoveDirection,
};
pub use project::{
    Project, ProjectColor, ProjectColorError, ProjectError, ProjectId, ProjectIdError,
    ProjectMuxSessionName, ProjectMuxSessionNameError, ProjectName, ProjectNameError,
};
pub use terminal::{SessionName, SessionNameError};
