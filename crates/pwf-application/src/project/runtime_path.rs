use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use pwf_models::project::HomeDirectory;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPath {
    path: PathBuf,
    identity: RuntimePathIdentity,
}

impl ResolvedPath {
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn identity(&self) -> &RuntimePathIdentity {
        &self.identity
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct RuntimePathIdentity(OsString);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RuntimePathError {
    #[error("path must not be empty")]
    Empty,
    #[error("path must not contain repeated separators")]
    RepeatedSeparator,
    #[error("path must not end with a separator")]
    TrailingSeparator,
    #[error("path must not contain `.` or `..` components")]
    DotComponent,
    #[error("drive-relative paths are not supported")]
    DriveRelative,
    #[error("home-relative path must contain only normal path components")]
    HomeRelativeComponent,
    #[cfg(windows)]
    #[error("path prefix is not supported")]
    UnsupportedPrefix,
    #[error("home directory must be absolute")]
    RelativeHome,
}

/// Resolves one managed-project path for runtime use.
pub fn resolve(path: &str, home: &HomeDirectory) -> Result<ResolvedPath, RuntimePathError> {
    host::resolve(path, home.as_path())
}

fn home_relative_remainder(path: &str) -> Option<&str> {
    path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\"))
}

#[cfg(unix)]
mod host {
    use std::{
        ffi::{OsStr, OsString},
        os::unix::ffi::{OsStrExt, OsStringExt},
        path::{Component, Path, PathBuf},
    };

    use super::{ResolvedPath, RuntimePathError, RuntimePathIdentity, home_relative_remainder};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum PathRoot {
        Relative,
        Unix,
        Drive(u8),
    }

    struct ParsedPath {
        root: PathRoot,
        components: Vec<OsString>,
    }

    impl ParsedPath {
        fn parse(path: &OsStr) -> Result<Self, RuntimePathError> {
            let bytes = path.as_bytes();
            bytes.first().ok_or(RuntimePathError::Empty)?;

            let (root, remainder) = parse_root(bytes)?;
            let root_only = root != PathRoot::Relative && remainder.is_empty();
            let components = parse_components(remainder, root_only)?;

            Ok(Self { root, components })
        }

        fn append(&mut self, components: Vec<OsString>) {
            self.components.extend(components);
        }

        fn identity(&self) -> RuntimePathIdentity {
            runtime_path_identity(self.root, &self.components)
        }

        fn to_path_buf(&self) -> PathBuf {
            runtime_path_buf(self.root, &self.components)
        }
    }

    fn runtime_path_identity(root: PathRoot, components: &[OsString]) -> RuntimePathIdentity {
        let mut identity = identity_prefix(root);
        let mut components = components.iter();
        if let Some(first) = components.next() {
            append_identity_component(&mut identity, first, root);
        }
        for component in components {
            identity.push(b'/');
            append_identity_component(&mut identity, component, root);
        }
        RuntimePathIdentity(OsString::from_vec(identity))
    }

    fn runtime_path_buf(root: PathRoot, components: &[OsString]) -> PathBuf {
        let mut bytes = path_prefix(root);
        let mut components = components.iter();
        if let Some(first) = components.next() {
            bytes.extend(first.as_bytes());
        }
        for component in components {
            bytes.push(b'/');
            bytes.extend(component.as_bytes());
        }
        PathBuf::from(OsString::from_vec(bytes))
    }

    fn identity_prefix(root: PathRoot) -> Vec<u8> {
        match root {
            PathRoot::Relative => b"relative:".to_vec(),
            PathRoot::Unix => b"unix:/".to_vec(),
            PathRoot::Drive(drive) => {
                let mut prefix = b"drive:".to_vec();
                prefix.extend([drive.to_ascii_lowercase(), b':', b'/']);
                prefix
            }
        }
    }

    fn append_identity_component(identity: &mut Vec<u8>, component: &OsStr, root: PathRoot) {
        let start = identity.len();
        identity.extend_from_slice(component.as_bytes());
        if matches!(root, PathRoot::Drive(_)) {
            identity[start..].make_ascii_lowercase();
        }
    }

    fn path_prefix(root: PathRoot) -> Vec<u8> {
        match root {
            PathRoot::Relative => Vec::new(),
            PathRoot::Unix => vec![b'/'],
            PathRoot::Drive(drive) => vec![drive.to_ascii_uppercase(), b':', b'/'],
        }
    }

    pub(super) fn resolve(path: &str, home: &Path) -> Result<ResolvedPath, RuntimePathError> {
        let parsed = if path == "~" {
            parse_home(home)?
        } else if let Some(remainder) = home_relative_remainder(path) {
            let components = parse_home_relative(remainder)?;
            let mut home = parse_home(home)?;
            home.append(components);
            home
        } else {
            ParsedPath::parse(OsStr::new(path))?
        };

        Ok(ResolvedPath {
            path: parsed.to_path_buf(),
            identity: parsed.identity(),
        })
    }

    fn parse_home(home: &Path) -> Result<ParsedPath, RuntimePathError> {
        let home = ParsedPath::parse(home.as_os_str())?;
        if home.root == PathRoot::Relative {
            return Err(RuntimePathError::RelativeHome);
        }
        Ok(home)
    }

    fn parse_home_relative(remainder: &str) -> Result<Vec<OsString>, RuntimePathError> {
        let bytes = OsStr::new(remainder).as_bytes();
        if bytes.first().is_some_and(|byte| is_separator(*byte)) {
            return Err(RuntimePathError::RepeatedSeparator);
        }
        let components = parse_components(bytes, false)?;
        if components
            .iter()
            .any(|component| has_portable_drive_prefix(component) || !is_normal(component))
        {
            return Err(RuntimePathError::HomeRelativeComponent);
        }
        Ok(components)
    }

    fn parse_root(bytes: &[u8]) -> Result<(PathRoot, &[u8]), RuntimePathError> {
        if is_separator(bytes[0]) {
            return parse_unix_root(bytes);
        }

        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return parse_drive_root(bytes);
        }

        Ok((PathRoot::Relative, bytes))
    }

    fn parse_unix_root(bytes: &[u8]) -> Result<(PathRoot, &[u8]), RuntimePathError> {
        if bytes.get(1).is_some_and(|byte| is_separator(*byte)) {
            return Err(RuntimePathError::RepeatedSeparator);
        }
        Ok((PathRoot::Unix, &bytes[1..]))
    }

    fn parse_drive_root(bytes: &[u8]) -> Result<(PathRoot, &[u8]), RuntimePathError> {
        let remainder = &bytes[2..];
        let Some(remainder) = remainder
            .first()
            .filter(|byte| is_separator(**byte))
            .map(|_| &remainder[1..])
        else {
            return Err(RuntimePathError::DriveRelative);
        };
        if remainder.first().is_some_and(|byte| is_separator(*byte)) {
            return Err(RuntimePathError::RepeatedSeparator);
        }
        Ok((PathRoot::Drive(bytes[0]), remainder))
    }

    fn parse_components(
        remainder: &[u8],
        root_only: bool,
    ) -> Result<Vec<OsString>, RuntimePathError> {
        match (remainder.is_empty(), root_only) {
            (true, true) => return Ok(Vec::new()),
            (true, false) => return Err(RuntimePathError::Empty),
            (false, _) => {}
        }
        if remainder.last().is_some_and(|byte| is_separator(*byte)) {
            return Err(RuntimePathError::TrailingSeparator);
        }

        remainder
            .split(|byte| is_separator(*byte))
            .map(parse_component)
            .collect()
    }

    fn parse_component(component: &[u8]) -> Result<OsString, RuntimePathError> {
        if component.is_empty() {
            return Err(RuntimePathError::RepeatedSeparator);
        }
        if matches!(component, b"." | b"..") {
            return Err(RuntimePathError::DotComponent);
        }
        Ok(OsString::from_vec(component.to_vec()))
    }

    fn is_normal(component: &OsStr) -> bool {
        let mut components = Path::new(component).components();
        matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
    }

    fn has_portable_drive_prefix(component: &OsStr) -> bool {
        let bytes = component.as_bytes();
        bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
    }

    fn is_separator(byte: u8) -> bool {
        matches!(byte, b'/' | b'\\')
    }
}

#[cfg(windows)]
#[path = "runtime_path/windows.rs"]
mod host;

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use pwf_models::project::HomeDirectory;

    use super::{ResolvedPath, RuntimePathError};

    fn resolve(path: &str, home: &Path) -> Result<ResolvedPath, RuntimePathError> {
        super::resolve(path, &HomeDirectory::new(PathBuf::from(home)))
    }

    #[test]
    fn home_relative_and_absolute_paths_have_the_same_identity() {
        let home = Path::new("/home/tester");
        let home_relative = resolve("~/tasks/shared", home).unwrap();
        let absolute = resolve("/home/tester/tasks/shared", home).unwrap();

        assert_eq!(home_relative.identity(), absolute.identity());
        assert_eq!(home_relative.path(), Path::new("/home/tester/tasks/shared"));
    }

    #[test]
    fn windows_and_mixed_separators_have_a_portable_identity() {
        let home = Path::new(r"C:\Users\tester");
        let home_relative = resolve(r"~\tasks/shared", home).unwrap();
        let absolute = resolve(r"C:/Users\tester\tasks\shared", home).unwrap();

        assert_eq!(home_relative.identity(), absolute.identity());
    }

    #[test]
    fn repeated_separators_are_rejected() {
        for raw in [
            "~//tmp/tasks",
            r"~\\tmp\tasks",
            r"~/\tmp/tasks",
            r"~\/tmp/tasks",
            "~/tasks//shared",
            r"~\tasks\\shared",
        ] {
            let error = resolve(raw, Path::new("/home/tester")).unwrap_err();

            assert_eq!(
                error.to_string(),
                "path must not contain repeated separators",
                "accepted or misclassified {raw:?}"
            );
        }
    }

    #[test]
    fn home_relative_windows_prefixes_are_rejected_portably() {
        for raw in [
            "~/D:/tasks",
            "~/D:tasks",
            r"~\D:\tasks",
            r"~\D:tasks",
            "~/nested/D:/tasks",
        ] {
            let error = resolve(raw, Path::new("/home/tester")).unwrap_err();

            assert_eq!(
                error.to_string(),
                "home-relative path must contain only normal path components",
                "accepted or misclassified {raw:?}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn native_home_relative_prefixes_and_roots_are_rejected() {
        for raw in [
            r"~\D:\tasks",
            r"~\D:tasks",
            r"~\\server\share\tasks",
            r"~\\?\D:\tasks",
            r"~\nested\D:\tasks",
        ] {
            assert!(
                resolve(raw, Path::new(r"C:\Users\tester")).is_err(),
                "accepted {raw:?}"
            );
        }
    }

    #[test]
    fn dot_components_are_rejected_for_home_and_absolute_paths() {
        for raw in [
            "~/tasks/./shared",
            "~/tasks/../shared",
            r"~\tasks\..\shared",
            "/srv/tasks/./shared",
            r"C:\tasks\..\shared",
        ] {
            let error = resolve(raw, Path::new("/home/tester")).unwrap_err();

            assert_eq!(
                error.to_string(),
                "path must not contain `.` or `..` components",
                "accepted or misclassified {raw:?}"
            );
        }
    }

    #[test]
    fn safe_non_home_absolute_paths_remain_unchanged() {
        let resolved = resolve("/srv/foo/tasks", Path::new("/home/tester")).unwrap();

        assert_eq!(resolved.path(), Path::new("/srv/foo/tasks"));
    }
}
