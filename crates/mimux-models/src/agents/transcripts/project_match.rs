/// Suffix of the sibling directory that holds a project's worktrees.
const PROJECT_WORKTREES_SUFFIX: &str = ".worktrees/";

/// How strongly a session's working directory belongs to a project: the length of the project
/// path it matches when the directory is the project, lies under it, or lies under its
/// `<path>.worktrees/` sibling.
#[must_use]
pub fn project_match_length(cwd: &str, project_path: &str) -> Option<usize> {
    let project = match project_path.trim_end_matches('/') {
        "" if project_path.starts_with('/') => "/",
        trimmed => trimmed,
    };
    if project.is_empty() {
        return None;
    }
    let rest = cwd.strip_prefix(project)?;
    let under = rest.is_empty()
        || rest.starts_with('/')
        || project == "/"
        || rest.starts_with(PROJECT_WORKTREES_SUFFIX);
    under.then_some(project.len())
}

/// The project a session belongs to: the longest path among `projects` that the session's
/// working directory matches, as [`project_match_length`] decides.
pub fn project_for_cwd<'p, P>(
    cwd: &str,
    projects: impl IntoIterator<Item = &'p P>,
    path_of: impl Fn(&P) -> &str,
) -> Option<&'p P> {
    projects
        .into_iter()
        .filter_map(|project| {
            project_match_length(cwd, path_of(project)).map(|length| (length, project))
        })
        .max_by_key(|(length, _)| *length)
        .map(|(_, project)| project)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_matches_its_project_its_subdirectories_and_its_worktrees() {
        assert_eq!(project_match_length("/code/app", "/code/app"), Some(9));
        assert_eq!(
            project_match_length("/code/app/crates/x", "/code/app/"),
            Some(9)
        );
        assert_eq!(
            project_match_length("/code/app.worktrees/feature", "/code/app"),
            Some(9)
        );
        assert_eq!(
            project_match_length("/code/app.worktrees/feature/src", "/code/app"),
            Some(9)
        );
        assert_eq!(project_match_length("/code/apple", "/code/app"), None);
        assert_eq!(
            project_match_length("/code/app.worktrees", "/code/app"),
            None
        );
        assert_eq!(project_match_length("/code", "/code/app"), None);
        assert_eq!(project_match_length("/code", ""), None);
        assert_eq!(project_match_length("/code", "/"), Some(1));
    }

    #[test]
    fn the_longest_matching_project_wins() {
        let projects = ["/code", "/code/app", "/code/app/tools", "/other"];
        let owner = |cwd| project_for_cwd(cwd, &projects, |path| path).copied();
        assert_eq!(owner("/code/app/src"), Some("/code/app"));
        assert_eq!(owner("/code/app/tools/x"), Some("/code/app/tools"));
        assert_eq!(owner("/code/app.worktrees/f"), Some("/code/app"));
        assert_eq!(owner("/code/web"), Some("/code"));
        assert_eq!(owner("/tmp"), None);
    }
}
