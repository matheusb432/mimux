//! Asks a box, in one shell script that needs only `sh`, `uname`, `ldconfig`, `tr`, `grep`,
//! and `head` there, for its kernel and architecture and what it lacks of the files a build
//! loads.

use std::collections::BTreeMap;

use anyhow::Context as _;
use mimux_models::build_delivery::{
    ArtifactRequirements, BoxPlatform, Dependency, Machine, SymbolVersion,
};

const PROBE_PATH_PREFIX: &str = "path:";
const PROBE_LIBRARY_PREFIX: &str = "library:";
const PROBE_VERSION_PREFIX: &str = "version:";
/// Separates a library's linker cache flags from its name in a probe argument.
const LIBRARY_ARGUMENT_SEPARATOR: char = ':';
/// Separates a file from a version it lacks in the probe's output.
const PROBE_OUTPUT_SEPARATOR: char = '\t';

/// Prints a box's kernel and architecture, and then what it lacks of the files its arguments
/// name: `path:PATH` for a file at a path, or `library:FLAGS:LIBRARY` for the first linker cache
/// entry for LIBRARY whose flags start with FLAGS, each followed by a `version:NAME` argument for
/// every symbol version the file must define. It prints the path or LIBRARY of a file it cannot
/// read, and `NAME<TAB>VERSION` for each version a file lacks.
///
/// A file defines a version when the name appears in it as a whole NUL-terminated string, as in
/// the dynamic string table its `.gnu.version_d` section points into. A name the linker stored as
/// the tail of a longer one, such as libgomp's `OMP_5.0` inside `GOMP_5.0`, reads as missing.
/// `ldconfig` lives in `sbin` on some distributions.
pub(super) const PLATFORM_PROBE_SCRIPT: &str = r#"PATH="$PATH:/usr/sbin:/sbin"
LC_ALL=C
export LC_ALL
uname -sm
tab=$(printf '\t')
newline='
'
cache=$(ldconfig -p 2>/dev/null)
name=
file=
versions=
report() {
  [ -n "$name" ] || return 0
  if [ ! -r "$file" ]; then
    printf '%s\n' "$name"
    return 0
  fi
  [ -n "$versions" ] || return 0
  defined=$newline$(tr '\0' '\n' < "$file" | grep -xF -e "$versions")$newline
  printf '%s\n' "$versions" | while IFS= read -r version; do
    case $defined in
      *"$newline$version$newline"*) ;;
      *) printf '%s\t%s\n' "$name" "$version" ;;
    esac
  done
}
for argument do
  case $argument in
    version:*)
      versions=$versions${versions:+$newline}${argument#version:}
      continue ;;
  esac
  report
  versions=
  case $argument in
    path:*)
      name=${argument#path:}
      file=$name ;;
    library:*)
      library=${argument#library:}
      name=${library#*:}
      file=$(printf '%s\n' "$cache" | grep -F -e "$tab$name (${library%%:*}" | head -n 1)
      file=${file##*' => '} ;;
  esac
done
report"#;

/// The arguments [`PLATFORM_PROBE_SCRIPT`] checks on the box that would run a build.
pub(super) fn probe_arguments(requirements: &ArtifactRequirements) -> Vec<String> {
    requirements
        .dependencies()
        .flat_map(|(dependency, versions)| {
            std::iter::once(dependency_argument(dependency)).chain(
                versions
                    .iter()
                    .map(|version| format!("{PROBE_VERSION_PREFIX}{version}")),
            )
        })
        .collect()
}

fn dependency_argument(dependency: &Dependency) -> String {
    match dependency {
        Dependency::Path(path) => format!("{PROBE_PATH_PREFIX}{path}"),
        Dependency::Library(library) => format!(
            "{PROBE_LIBRARY_PREFIX}{}{LIBRARY_ARGUMENT_SEPARATOR}{}",
            library.cache_flags, library.name
        ),
    }
}

/// Parses the probe's output.
pub(super) fn parse_platform(output: &str) -> anyhow::Result<BoxPlatform> {
    let mut lines = output.lines().map(str::trim);
    let machine = lines
        .next()
        .filter(|line| !line.is_empty())
        .context("the platform probe printed no kernel and architecture")?;
    let mut files_missing = Vec::new();
    let mut versions_missing = BTreeMap::<String, Vec<SymbolVersion>>::new();
    for line in lines.filter(|line| !line.is_empty()) {
        match line.split_once(PROBE_OUTPUT_SEPARATOR) {
            Some((file, version)) => versions_missing
                .entry(file.to_owned())
                .or_default()
                .push(SymbolVersion::new(version.to_owned())),
            None => files_missing.push(line.to_owned()),
        }
    }
    Ok(BoxPlatform {
        machine: Machine::new(machine.to_owned()),
        files_missing,
        versions_missing,
    })
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, process::Command};

    use mimux_models::build_delivery::{
        ArtifactRequirements, BoxPlatform, Dependency, Machine, SymbolVersion, incompatibilities,
    };

    use super::{PLATFORM_PROBE_SCRIPT, parse_platform, probe_arguments};

    fn versions(names: &[&str]) -> Vec<SymbolVersion> {
        names
            .iter()
            .map(|name| SymbolVersion::new((*name).to_owned()))
            .collect()
    }

    fn probe_this_box(arguments: &[String]) -> BoxPlatform {
        let output = Command::new("sh")
            .args(["-c", PLATFORM_PROBE_SCRIPT, "sh"])
            .args(arguments)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        parse_platform(&String::from_utf8(output.stdout).unwrap()).unwrap()
    }

    #[test]
    fn requirements_name_each_file_and_the_versions_required_of_it() {
        let mut requirements = ArtifactRequirements::default();
        requirements.require(
            Dependency::Path("/lib64/ld-linux-x86-64.so.2".to_owned()),
            [],
        );
        requirements.require(
            Dependency::from_needed("libc.so.6".to_owned(), "libc6,x86-64"),
            versions(&["GLIBC_2.2.5", "GLIBC_2.34"]),
        );

        assert_eq!(
            probe_arguments(&requirements),
            [
                "path:/lib64/ld-linux-x86-64.so.2",
                "library:libc6,x86-64:libc.so.6",
                "version:GLIBC_2.2.5",
                "version:GLIBC_2.34",
            ]
        );
    }

    #[test]
    fn probe_output_names_the_machine_and_what_is_missing() {
        assert_eq!(
            parse_platform(
                "Linux x86_64\n/lib/ld.so\nlibfoo.so.1\nlibstdc++.so.6\tGLIBCXX_3.4.33\n\
                 libc.so.6\tGLIBC_2.44\nlibstdc++.so.6\tCXXABI_1.3.15"
            )
            .unwrap(),
            BoxPlatform {
                machine: Machine::new("Linux x86_64".to_owned()),
                files_missing: vec!["/lib/ld.so".to_owned(), "libfoo.so.1".to_owned()],
                versions_missing: BTreeMap::from([
                    ("libc.so.6".to_owned(), versions(&["GLIBC_2.44"])),
                    (
                        "libstdc++.so.6".to_owned(),
                        versions(&["GLIBCXX_3.4.33", "CXXABI_1.3.15"])
                    ),
                ]),
            }
        );
        assert!(parse_platform("").is_err());
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn this_box_runs_its_own_build() {
        let executable = std::env::current_exe().unwrap();
        let requirements = super::super::elf::read_requirements([executable.as_path()]).unwrap();

        let platform = probe_this_box(&probe_arguments(&requirements));

        assert_eq!(
            incompatibilities(&platform.machine.clone(), &requirements, &platform),
            []
        );
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn the_probe_reports_absent_files_and_versions_their_files_do_not_define() {
        let directory = tempfile::tempdir().unwrap();
        let library = directory.path().join("libstdc++.so.6");
        std::fs::write(
            &library,
            b"\x7fELF\0GLIBCXX_3.4\0GLIBCXX_3.4.32\0_ZNSt6vectorGLIBCXX_3.4.31\0CXXABI_1.3\0",
        )
        .unwrap();
        let library = library.to_str().unwrap();
        let arguments = [
            "path:/bin/sh".to_owned(),
            "path:/nonexistent/ld.so".to_owned(),
            "library::libc.so.6".to_owned(),
            "library::libmimux-absent.so.1".to_owned(),
            "version:MIMUX_1.0".to_owned(),
            "library:no-such-abi:libc.so.6".to_owned(),
            format!("path:{library}"),
            "version:CXXABI_1.3".to_owned(),
            "version:GLIBCXX_3.4".to_owned(),
            "version:GLIBCXX_3.4.3".to_owned(),
            "version:GLIBCXX_3.4.31".to_owned(),
            "version:GLIBCXX_3.4.32".to_owned(),
            "version:GLIBCXX_3.4.33".to_owned(),
        ];

        let platform = probe_this_box(&arguments);

        assert_eq!(
            platform.files_missing,
            ["/nonexistent/ld.so", "libmimux-absent.so.1", "libc.so.6"]
        );
        assert_eq!(
            platform.versions_missing,
            BTreeMap::from([(
                library.to_owned(),
                versions(&["GLIBCXX_3.4.3", "GLIBCXX_3.4.31", "GLIBCXX_3.4.33"])
            )])
        );
    }
}
