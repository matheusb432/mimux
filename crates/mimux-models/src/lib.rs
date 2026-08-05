//! Shared entities and value objects without runtime or I/O dependencies.

pub mod profiles;
pub mod project;
pub mod terminal;

pub use profiles::{
    Profile, ProfileError, ProfileName, Profiles, ProfilesError, ProjectAppearance,
    ProjectAppearanceError, ProjectColor, ProjectIcon,
};
pub use project::{Project, ProjectError};
pub use terminal::{SessionName, SessionNameError};
