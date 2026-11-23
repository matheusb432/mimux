//! Reads what built files need from the box that runs them: their program interpreters, their
//! `NEEDED` libraries, and the symbol versions they require of each (`.gnu.version_r`). Weak
//! version requirements, which the dynamic loader lets a box lack, are left out. Files that are
//! not ELF need nothing.

use std::{fs, path::Path};

use anyhow::{Context as _, bail};
use mimux_models::build_delivery::{ArtifactRequirements, Dependency, SymbolVersion};
use object::{
    Endianness, FileKind,
    elf::{self, FileHeader32, FileHeader64},
    read::elf::{FileHeader, ProgramHeader as _},
};

/// Bounds reading one artifact into memory.
const ARTIFACT_BYTES_MAX: u64 = 1 << 30;

pub(super) fn read_requirements(
    paths: impl IntoIterator<Item = impl AsRef<Path>>,
) -> anyhow::Result<ArtifactRequirements> {
    let mut requirements = ArtifactRequirements::default();
    for path in paths {
        let path = path.as_ref();
        add_file(&mut requirements, path)
            .with_context(|| format!("reading what {} needs to run", path.display()))?;
    }
    Ok(requirements)
}

fn add_file(requirements: &mut ArtifactRequirements, path: &Path) -> anyhow::Result<()> {
    if fs::metadata(path)?.len() > ARTIFACT_BYTES_MAX {
        bail!("it is larger than {} MiB", ARTIFACT_BYTES_MAX >> 20);
    }
    let data = fs::read(path)?;
    match FileKind::parse(data.as_slice()) {
        Ok(FileKind::Elf32) => add_elf::<FileHeader32<Endianness>>(requirements, &data),
        Ok(FileKind::Elf64) => add_elf::<FileHeader64<Endianness>>(requirements, &data),
        _ => Ok(()),
    }
}

fn add_elf<Elf: FileHeader<Endian = Endianness>>(
    requirements: &mut ArtifactRequirements,
    data: &[u8],
) -> anyhow::Result<()> {
    let header = Elf::parse(data)?;
    let endian = header.endian()?;
    let cache_flags = linker_cache_flags(header.e_machine(endian), header.is_class_64());
    for segment in header.program_headers(endian, data)? {
        if let Some(interpreter) = segment.interpreter(endian, data)? {
            requirements.require(Dependency::Path(utf8(interpreter)?), []);
        }
    }
    let sections = header.sections(endian, data)?;
    let dynamic = sections.dynamic_table(endian, data)?;
    for entry in &dynamic {
        if entry.tag == elf::DT_NEEDED {
            let name = utf8(dynamic.string(entry)?)?;
            requirements.require(Dependency::from_needed(name, cache_flags), []);
        }
    }
    let Some((mut needs, link)) = sections.gnu_verneed(endian, data)? else {
        return Ok(());
    };
    let strings = sections.strings(endian, data, link)?;
    while let Some((need, auxiliaries)) = needs.next()? {
        let file = Dependency::from_needed(utf8(need.file(endian, strings)?)?, cache_flags);
        let versions = auxiliaries
            .filter(|auxiliary| {
                !matches!(auxiliary, Ok(auxiliary)
                    if auxiliary.vna_flags.get(endian).contains(elf::VER_FLG_WEAK))
            })
            .map(|auxiliary| Ok(SymbolVersion::new(utf8(auxiliary?.name(endian, strings)?)?)))
            .collect::<anyhow::Result<Vec<_>>>()?;
        requirements.require(file, versions);
    }
    Ok(())
}

/// The flags `ldconfig -p` prints for libraries of this ABI; empty, accepting any, for others.
fn linker_cache_flags(machine: elf::Machine, is_class_64: bool) -> &'static str {
    match (machine, is_class_64) {
        (elf::EM_X86_64, true) => "libc6,x86-64",
        (elf::EM_AARCH64, true) => "libc6,AArch64",
        _ => "",
    }
}

fn utf8(bytes: &[u8]) -> anyhow::Result<String> {
    std::str::from_utf8(bytes)
        .map(ToOwned::to_owned)
        .context("an ELF name is not UTF-8")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use mimux_models::build_delivery::{ArtifactRequirements, Dependency};

    use super::read_requirements;

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn a_dynamically_linked_binary_needs_its_interpreter_and_glibc_versions_of_libc() {
        let executable = std::env::current_exe().unwrap();

        let requirements = read_requirements([executable.as_path()]).unwrap();

        let mut dependencies = requirements.dependencies();
        assert!(
            dependencies.any(|(dependency, _)| matches!(
                dependency,
                Dependency::Path(path) if path.starts_with('/') && path.contains("ld-linux")
            )),
            "{requirements:?}"
        );
        let libc_versions = requirements
            .dependencies()
            .find_map(|(dependency, versions)| {
                matches!(dependency, Dependency::Library(library) if library.name == "libc.so.6")
                    .then_some(versions)
            })
            .unwrap();
        assert!(
            libc_versions
                .iter()
                .any(|version| version.as_str().starts_with("GLIBC_2.")),
            "{requirements:?}"
        );
    }

    #[test]
    fn files_that_are_not_elf_need_nothing() {
        let directory = tempfile::tempdir().unwrap();
        let script = directory.path().join("install.sh");
        fs::write(&script, "#!/bin/sh\necho installed\n").unwrap();

        assert_eq!(
            read_requirements([script.as_path()]).unwrap(),
            ArtifactRequirements::default()
        );
    }
}
