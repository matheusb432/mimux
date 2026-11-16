//! Calls every application service through its generated client, one hermetic server per service
//! family, and checks that the REST API is retired.

use super::*;

mod files;
mod profiles;
mod projects;
mod terminal;

/// Creates project `ONE` in `home/one`, showing Markdown files, and project `TWO` in `home/two`,
/// with a color and no selected extensions.
async fn create_projects_one_and_two(projects: &mut ProjectServiceClient<Channel>, home: &Path) {
    for (project_id, display_name, directory, mux_session_name, color, viewable_extensions) in [
        ("ONE", "one", home.join("one"), "one", None, vec!["md"]),
        (
            "TWO",
            "two",
            home.join("two"),
            "two",
            Some("#123456"),
            Vec::new(),
        ),
    ] {
        let project = mimux_models::NewProject {
            color: color.map(|color| mimux_models::ProjectColor::try_new(color).unwrap()),
            viewable_extensions: mimux_models::ViewableFileExtensions::try_new(
                viewable_extensions.into_iter().map(str::to_owned).collect(),
            )
            .unwrap(),
            ..support::new_project(project_id, display_name, directory, mux_session_name)
        };
        projects
            .create_project(support::create_project_request(&project))
            .await
            .unwrap();
    }
}
