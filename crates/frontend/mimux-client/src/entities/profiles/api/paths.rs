use std::fmt::{self, Display, Formatter};

use mimux_models::{ProfileName, SessionName};
use percent_encoding::utf8_percent_encode;

use crate::shared::url::URI_COMPONENT;

pub(super) enum ProfileApiPath<'a> {
    Profile {
        profile_name: &'a ProfileName,
    },
    ProfileProjects {
        profile_name: &'a ProfileName,
    },
    ProfileProject {
        profile_name: &'a ProfileName,
        project_session_name: &'a SessionName,
    },
    ProfileFileAccess {
        profile_name: &'a ProfileName,
    },
    ProfileProjectAppearance {
        profile_name: &'a ProfileName,
        project_session_name: &'a SessionName,
    },
}

impl Display for ProfileApiPath<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let encode = |input| utf8_percent_encode(input, URI_COMPONENT);

        match self {
            Self::Profile { profile_name } => {
                write!(f, "/profiles/{}", encode(profile_name.as_str()))
            }
            Self::ProfileProjects { profile_name } => {
                write!(f, "/profiles/{}/projects", encode(profile_name.as_str()))
            }
            Self::ProfileProject {
                profile_name,
                project_session_name,
            } => {
                write!(
                    f,
                    "/profiles/{}/projects/{}",
                    encode(profile_name.as_str()),
                    encode(project_session_name.as_ref()),
                )
            }
            Self::ProfileFileAccess { profile_name } => {
                write!(f, "/profiles/{}/file-access", encode(profile_name.as_str()))
            }
            Self::ProfileProjectAppearance {
                profile_name,
                project_session_name,
            } => {
                write!(
                    f,
                    "/profiles/{}/projects/{}/appearance",
                    encode(profile_name.as_str()),
                    encode(project_session_name.as_ref()),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_api_paths_encode_each_dynamic_segment() {
        let profile_name = ProfileName::try_new("work / focus").unwrap();
        let project_session_name = SessionName::try_new("project #1".to_owned()).unwrap();

        assert_eq!(
            ProfileApiPath::Profile {
                profile_name: &profile_name,
            }
            .to_string(),
            "/profiles/work%20%2F%20focus"
        );
        assert_eq!(
            ProfileApiPath::ProfileProjects {
                profile_name: &profile_name,
            }
            .to_string(),
            "/profiles/work%20%2F%20focus/projects"
        );
        assert_eq!(
            ProfileApiPath::ProfileProject {
                profile_name: &profile_name,
                project_session_name: &project_session_name,
            }
            .to_string(),
            "/profiles/work%20%2F%20focus/projects/project__1"
        );
        assert_eq!(
            ProfileApiPath::ProfileFileAccess {
                profile_name: &profile_name,
            }
            .to_string(),
            "/profiles/work%20%2F%20focus/file-access"
        );
        assert_eq!(
            ProfileApiPath::ProfileProjectAppearance {
                profile_name: &profile_name,
                project_session_name: &project_session_name,
            }
            .to_string(),
            "/profiles/work%20%2F%20focus/projects/project__1/appearance"
        );
    }
}
