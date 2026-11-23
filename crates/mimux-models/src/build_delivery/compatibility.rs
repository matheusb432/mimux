//! Whether another box runs this box's build as it is.
//!
//! The artifacts' ELF headers name what they load: program interpreters, `NEEDED` libraries, and
//! the symbol versions they require of each of those files, such as glibc's `GLIBC_2.34`. A box
//! runs them when it has this box's kernel and architecture, every file they load, and every
//! version they require in the file that provides it, whatever its distribution or glibc release.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

/// glibc's interface between its own libraries, which differs between builds of one release.
pub const GLIBC_PRIVATE_VERSION: &str = "GLIBC_PRIVATE";

/// A box's kernel name and architecture, as `uname -sm` prints them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Machine(String);

impl Machine {
    #[must_use]
    pub const fn new(kernel_and_architecture: String) -> Self {
        Self(kernel_and_architecture)
    }
}

impl fmt::Display for Machine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A symbol version a file defines and an artifact requires of it, such as `GLIBCXX_3.4.30`.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct SymbolVersion(String);

impl SymbolVersion {
    #[must_use]
    pub const fn new(name: String) -> Self {
        Self(name)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SymbolVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A `NEEDED` library and the flags `ldconfig -p` prints for libraries of the ABI that loads it,
/// such as `libc6,x86-64`. Empty flags accept a library of any ABI.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Library {
    pub cache_flags: &'static str,
    pub name: String,
}

/// A file an artifact loads.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Dependency {
    /// A program interpreter, or a `NEEDED` entry that names a path.
    Path(String),
    /// A `NEEDED` library, which the dynamic loader finds through the linker cache.
    Library(Library),
}

impl Dependency {
    /// The file a `NEEDED` entry names, found through the linker cache by `cache_flags` unless it
    /// names a path.
    #[must_use]
    pub fn from_needed(name: String, cache_flags: &'static str) -> Self {
        if name.contains('/') {
            Self::Path(name)
        } else {
            Self::Library(Library { cache_flags, name })
        }
    }
}

/// What a set of artifacts needs from the box that runs them: each file they load, with the
/// symbol versions they require it to define.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ArtifactRequirements {
    dependencies: BTreeMap<Dependency, BTreeSet<SymbolVersion>>,
}

impl ArtifactRequirements {
    /// Adds `dependency`, which must define `versions` besides those already required of it.
    pub fn require(
        &mut self,
        dependency: Dependency,
        versions: impl IntoIterator<Item = SymbolVersion>,
    ) {
        self.dependencies
            .entry(dependency)
            .or_default()
            .extend(versions);
    }

    pub fn dependencies(&self) -> impl Iterator<Item = (&Dependency, &BTreeSet<SymbolVersion>)> {
        self.dependencies.iter()
    }

    fn requires_version(&self, name: &str) -> bool {
        self.dependencies
            .values()
            .flatten()
            .any(|version| version.as_str() == name)
    }
}

/// What another box reports about running a build.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BoxPlatform {
    pub machine: Machine,
    /// The probed files it lacks, by path or library name.
    pub files_missing: Vec<String>,
    /// The required symbol versions each probed file lacks, by its path or library name.
    pub versions_missing: BTreeMap<String, Vec<SymbolVersion>>,
}

/// Why a box cannot run this box's build.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Incompatibility {
    Machine {
        this_box: Machine,
        receiver: Machine,
    },
    GlibcPrivate,
    FilesMissing(Vec<String>),
    VersionsMissing {
        file: String,
        versions: Vec<SymbolVersion>,
    },
}

impl fmt::Display for Incompatibility {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Machine { this_box, receiver } => {
                write!(formatter, "it runs {receiver}, not {this_box}")
            }
            Self::GlibcPrivate => write!(
                formatter,
                "the build needs {GLIBC_PRIVATE_VERSION}, which differs between glibc builds"
            ),
            Self::FilesMissing(files) => write!(formatter, "it lacks {}", files.join(", ")),
            Self::VersionsMissing { file, versions } => write!(
                formatter,
                "its {file} lacks {}",
                versions
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

/// Every reason the box `receiver` describes cannot run artifacts with `requirements` that this
/// box, on `this_box`, built; none when it runs them.
#[must_use]
pub fn incompatibilities(
    this_box: &Machine,
    requirements: &ArtifactRequirements,
    receiver: &BoxPlatform,
) -> Vec<Incompatibility> {
    if receiver.machine != *this_box {
        return vec![Incompatibility::Machine {
            this_box: this_box.clone(),
            receiver: receiver.machine.clone(),
        }];
    }
    let mut found = Vec::new();
    if requirements.requires_version(GLIBC_PRIVATE_VERSION) {
        found.push(Incompatibility::GlibcPrivate);
    }
    if !receiver.files_missing.is_empty() {
        found.push(Incompatibility::FilesMissing(
            receiver.files_missing.clone(),
        ));
    }
    found.extend(receiver.versions_missing.iter().map(|(file, versions)| {
        Incompatibility::VersionsMissing {
            file: file.clone(),
            versions: versions.clone(),
        }
    }));
    found
}

#[cfg(test)]
mod tests {
    use super::{
        ArtifactRequirements, BoxPlatform, Dependency, Incompatibility, Machine, SymbolVersion,
        incompatibilities,
    };

    fn machine(value: &str) -> Machine {
        Machine::new(value.to_owned())
    }

    fn versions(names: &[&str]) -> Vec<SymbolVersion> {
        names
            .iter()
            .map(|name| SymbolVersion::new((*name).to_owned()))
            .collect()
    }

    fn platform(files_missing: &[&str], versions_missing: &[(&str, &[&str])]) -> BoxPlatform {
        BoxPlatform {
            machine: machine("Linux x86_64"),
            files_missing: files_missing
                .iter()
                .map(|file| (*file).to_owned())
                .collect(),
            versions_missing: versions_missing
                .iter()
                .map(|(file, names)| ((*file).to_owned(), versions(names)))
                .collect(),
        }
    }

    fn requirements(dependencies: &[(&str, &[&str])]) -> ArtifactRequirements {
        let mut requirements = ArtifactRequirements::default();
        for (library, names) in dependencies {
            requirements.require(
                Dependency::from_needed((*library).to_owned(), "libc6,x86-64"),
                versions(names),
            );
        }
        requirements
    }

    #[test]
    fn a_box_runs_the_build_when_it_has_every_file_and_version() {
        let requirements = requirements(&[("libc.so.6", &["GLIBC_2.39"])]);

        assert_eq!(
            incompatibilities(&machine("Linux x86_64"), &requirements, &platform(&[], &[])),
            []
        );
        assert_eq!(
            incompatibilities(
                &machine("Linux x86_64"),
                &ArtifactRequirements::default(),
                &platform(&[], &[])
            ),
            [],
            "a static build needs nothing"
        );
    }

    #[test]
    fn a_box_cannot_run_the_build_when_a_library_lacks_a_version_or_a_file_is_missing() {
        let requirements = requirements(&[
            ("libc.so.6", &["GLIBC_2.34", "GLIBC_2.44"]),
            ("libstdc++.so.6", &["CXXABI_1.3.15", "GLIBCXX_3.4.33"]),
        ]);
        let receiver = platform(
            &["libfoo.so.1"],
            &[
                ("libc.so.6", &["GLIBC_2.44"]),
                ("libstdc++.so.6", &["CXXABI_1.3.15", "GLIBCXX_3.4.33"]),
            ],
        );

        let found = incompatibilities(&machine("Linux x86_64"), &requirements, &receiver);

        assert_eq!(
            found.iter().map(ToString::to_string).collect::<Vec<_>>(),
            [
                "it lacks libfoo.so.1",
                "its libc.so.6 lacks GLIBC_2.44",
                "its libstdc++.so.6 lacks CXXABI_1.3.15, GLIBCXX_3.4.33",
            ]
        );
    }

    #[test]
    fn a_build_needing_glibc_private_or_another_machine_runs_on_no_other_box() {
        let private = requirements(&[("libc.so.6", &["GLIBC_PRIVATE"])]);
        let this_box = machine("Linux x86_64");

        assert_eq!(
            incompatibilities(&this_box, &private, &platform(&[], &[])),
            [Incompatibility::GlibcPrivate]
        );
        let arm = BoxPlatform {
            machine: machine("Linux aarch64"),
            ..platform(&[], &[])
        };
        assert_eq!(
            incompatibilities(&this_box, &private, &arm),
            [Incompatibility::Machine {
                this_box,
                receiver: machine("Linux aarch64"),
            }]
        );
    }
}
