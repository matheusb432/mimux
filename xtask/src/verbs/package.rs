use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context as _, Result, ensure};

#[derive(Clone, Copy, clap::ValueEnum)]
pub(crate) enum Target {
    #[value(name = "x86_64-unknown-linux-gnu")]
    LinuxX86,
    #[value(name = "aarch64-unknown-linux-gnu")]
    LinuxArm,
    #[value(name = "x86_64-pc-windows-msvc")]
    Windows,
}

fn copy_directory(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let output = destination.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_directory(&path, &output)?;
        } else {
            ensure!(kind.is_file(), "unexpected file type at {}", path.display());
            fs::copy(path, output)?;
        }
    }
    Ok(())
}

pub(crate) fn exec(root: &Path, target: Target, desktop: bool) -> Result<()> {
    use clap::ValueEnum as _;

    let windows = matches!(target, Target::Windows);
    ensure!(!windows || !desktop, "desktop packages require Linux");
    let value = target.to_possible_value().context("missing target name")?;
    let triple = value.get_name();
    let output = root.join("target/packages");
    fs::create_dir_all(&output)?;
    let temporary = tempfile::tempdir_in(&output)?;
    let stage = temporary.path().join("files");
    fs::create_dir(&stage)?;

    let binaries = root.join("target").join(triple).join("release");
    let notices =
        root.join("target/licenses")
            .join(triple)
            .join(if desktop { "desktop" } else { "core" });
    for file in ["LICENSE", "THIRD_PARTY_NOTICES", "THIRD_PARTY_LICENSES"] {
        fs::copy(notices.join(file), stage.join(file))
            .with_context(|| format!("copying {file}"))?;
    }
    let suffix = if windows { ".exe" } else { "" };
    let programs: &[&str] = if desktop {
        fs::copy(
            root.join("target/mimux-shell.zip"),
            stage.join("mimux-shell.zip"),
        )
        .context("copying the Mimux Shell package")?;
        &["mimux-gui", "mimux-pet"]
    } else {
        copy_directory(
            &root.join("crates/pwf-nvim/runtime"),
            &stage.join("pwf-runtime"),
        )?;
        &[
            "mimux",
            "mimux-server",
            "git-tools",
            "gtl",
            "pwf",
            "pwf-nvim",
            "pwf-mcp",
        ]
    };
    for &program in programs {
        let source = if program == "gtl" {
            "git-tools"
        } else {
            program
        };
        fs::copy(
            binaries.join(format!("{source}{suffix}")),
            stage.join(format!("{program}{suffix}")),
        )
        .with_context(|| format!("packaging {program}"))?;
    }

    let name = if desktop { "mimux-desktop" } else { "mimux" };
    let version = env!("CARGO_PKG_VERSION");
    let extension = if windows { "zip" } else { "tar.gz" };
    let filename = format!("{name}-{version}-{triple}.{extension}");
    let archive = temporary.path().join(&filename);
    // Git Bash can put GNU tar ahead of the Windows bsdtar that can write ZIP.
    let tar = if windows {
        PathBuf::from(std::env::var_os("SystemRoot").context("missing SystemRoot")?)
            .join("System32/tar.exe")
    } else {
        PathBuf::from("tar")
    };
    let mut command = Command::new(tar);
    command
        .current_dir(&stage)
        .arg(if windows { "-acf" } else { "-czf" })
        .arg(&archive);
    for file in fs::read_dir(&stage)? {
        command.arg(file?.file_name());
    }
    ensure!(command.status()?.success(), "could not create {filename}");
    fs::rename(archive, output.join(&filename))?;
    println!("Created {filename}");
    Ok(())
}
