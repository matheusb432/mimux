use std::fmt::{self, Display, Formatter};

use mimux_models::{ProfileName, ProjectId};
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
        project_id: &'a ProjectId,
    },
    ProfileFileFilter {
        profile_name: &'a ProfileName,
    },
    ProfileProjectAppearance {
        profile_name: &'a ProfileName,
        project_id: &'a ProjectId,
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
                project_id,
            } => {
                write!(
                    f,
                    "/profiles/{}/projects/{}",
                    encode(profile_name.as_str()),
                    encode(project_id.as_ref()),
                )
            }
            Self::ProfileFileFilter { profile_name } => {
                write!(f, "/profiles/{}/file-filter", encode(profile_name.as_str()))
            }
            Self::ProfileProjectAppearance {
                profile_name,
                project_id,
            } => {
                write!(
                    f,
                    "/profiles/{}/projects/{}/appearance",
                    encode(profile_name.as_str()),
                    encode(project_id.as_ref()),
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
        let project_id = ProjectId::try_new("LOM").unwrap();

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
                project_id: &project_id,
            }
            .to_string(),
            "/profiles/work%20%2F%20focus/projects/ARC"
        );
        assert_eq!(
            ProfileApiPath::ProfileFileFilter {
                profile_name: &profile_name,
            }
            .to_string(),
            "/profiles/work%20%2F%20focus/file-filter"
        );
        assert_eq!(
            ProfileApiPath::ProfileProjectAppearance {
                profile_name: &profile_name,
                project_id: &project_id,
            }
            .to_string(),
            "/profiles/work%20%2F%20focus/projects/ARC/appearance"
        );
    }
}
