use std::{fmt::Write as _, fs, path::Path, process::Command};

use anyhow::{Context as _, Result, ensure};

const WASM_TARGET: &str = "wasm32-unknown-unknown";

const BROWSER_LICENSES: &[&str] = &[
    "crates/mimux-browser/src/app/assets/fonts/LICENSE-INTER",
    "crates/mimux-browser/src/app/assets/fonts/LICENSE-MAPLE-MONO",
    "crates/mimux-browser/src/shared/ui/file_icon/assets/catppuccin-v1.26.0/LICENSE",
    "crates/mimux-browser/src/shared/ui/file_icon/assets/material-icon-theme-v5.38.1/LICENSE",
    "crates/mimux-browser/src/views/terminal/assets/xterm/LICENSE",
    "licenses/LICENSE-TAILWIND",
    "licenses/LICENSE-LUCIDE",
];

const GUI_LICENSES: &[&str] = &[
    "crates/mimux-terminal-renderer/fonts/LICENSE-NERD-FONTS",
    "crates/mimux-terminal-renderer/fonts/LICENSE-NOTO-EMOJI",
    "vendor/libghostty-vt-sys/LICENSE-GHOSTTY",
    "vendor/libghostty-vt-sys/LICENSE-APACHE",
    "licenses/LICENSE-LUCIDE",
    "licenses/LICENSE-MUSL",
    "licenses/LICENSE-SIMDUTF",
    "licenses/LICENSE-SIMDUTF-ISA",
    "licenses/LICENSE-UNICODE",
    "licenses/LICENSE-UTF8-DECODER",
    "licenses/LICENSE-UUCODE",
    "licenses/LICENSE-WUFFS",
    "licenses/LICENSE-X11-RGB",
    "licenses/LICENSE-ZIG",
];

fn append_assets(root: &Path, report: &mut String, paths: &[&str]) -> Result<()> {
    for path in paths {
        let text =
            fs::read_to_string(root.join(path)).with_context(|| format!("reading {path}"))?;
        ensure!(!text.trim().is_empty(), "empty license in {path}");
        writeln!(report, "\n{path}\n\n{text}")?;
    }
    Ok(())
}

fn scan(root: &Path, package: &str, target: &str) -> Result<String> {
    let mut command = Command::new("cargo");
    command.current_dir(root).args([
        "about",
        "generate",
        "--frozen",
        "--fail",
        "--config",
        "about.toml",
        "--manifest-path",
        &format!("crates/{package}/Cargo.toml"),
        "--target",
        target,
    ]);
    if package == "pwf-app" {
        command.args(["--features", "nvim mcp"]);
    }
    let output = command
        .arg("about.hbs")
        .output()
        .context("running cargo-about")?;
    ensure!(
        output.status.success(),
        "cargo-about failed for {package} on {target}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report = render(
        std::str::from_utf8(&output.stdout)?,
        include_str!("../../../licenses/mit-credits"),
        include_str!("../../../LICENSE"),
    )
    .with_context(|| format!("checking {package} licenses"))?;
    Ok(format!("{package} ({target})\n\n{report}"))
}

fn write(directory: &Path, artifact: &str, report: &str) -> Result<()> {
    let path = directory.join(artifact);
    fs::create_dir_all(&path)?;
    fs::write(path.join("LICENSE"), include_str!("../../../LICENSE"))?;
    fs::write(
        path.join("THIRD_PARTY_NOTICES"),
        include_str!("../../../THIRD_PARTY_NOTICES"),
    )?;
    fs::write(path.join("THIRD_PARTY_LICENSES"), report)?;
    Ok(())
}

pub(crate) fn exec(root: &Path, target: &str) -> Result<()> {
    let targets = Command::new("rustc")
        .args(["--print", "target-list"])
        .output()?;
    ensure!(
        targets.status.success()
            && std::str::from_utf8(&targets.stdout)?
                .lines()
                .any(|name| name == target),
        "unknown Rust target {target}"
    );
    let directory = root.join("target/licenses").join(target);
    let native = scan(root, "mimux", target)?;
    let browser = scan(root, "mimux-browser", WASM_TARGET)?;
    let mut server = format!("{native}\n{browser}");
    append_assets(root, &mut server, BROWSER_LICENSES)?;
    let pwf = scan(root, "pwf-app", target)?;
    let git = scan(root, "gtl-cli", target)?;
    let mut gui = scan(root, "mimux-gui", target)?;
    append_assets(root, &mut gui, GUI_LICENSES)?;
    let pet = scan(root, "mimux-pet", target)?;
    write(&directory, "mimux", &server)?;
    write(&directory, "pwf", &pwf)?;
    write(&directory, "git-tools", &git)?;
    write(&directory, "mimux-gui", &gui)?;
    write(&directory, "mimux-pet", &pet)?;
    write(&directory, "core", &format!("{server}\n{pwf}\n{git}"))?;
    write(&directory, "desktop", &format!("{gui}\n{pet}"))?;
    println!("Release notices written to {}", directory.display());
    Ok(())
}

fn append_credits(result: &mut String, name: &str, credits: &str) -> Result<()> {
    let mut found = false;
    for (names, notice) in credits.lines().filter_map(|row| row.split_once(" | ")) {
        if names.split_whitespace().any(|entry| entry == name) {
            writeln!(result, "{name}: {notice}")?;
            found = true;
        }
    }
    ensure!(
        found,
        "review the upstream MIT notice for {name} and add it to licenses/mit-credits"
    );
    Ok(())
}

fn render(report: &str, credits: &str, license: &str) -> Result<String> {
    let mut result = String::new();
    for line in report.lines() {
        if let Some(name) = line.strip_prefix("@mit ") {
            append_credits(&mut result, name, credits)?;
        } else if line == "@license" {
            result.push_str(license);
        } else {
            writeln!(result, "{line}")?;
        }
    }
    ensure!(
        !result.trim().is_empty()
            && !result.contains("Copyright (c) <year>")
            && !result.contains("Copyright <year>"),
        "missing license or copyright text"
    );
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_mit_text_includes_all_credits_and_the_grant() -> Result<()> {
        let report = "MIT\n@mit coral\n@license\n";
        let credits = "reef coral | Copyright A\ncoral | Copyright B\ncoral-reef | Copyright C";
        assert_eq!(
            render(report, credits, "MIT grant\n")?,
            "MIT\ncoral: Copyright A\ncoral: Copyright B\nMIT grant\n"
        );
        assert!(render(report, "coral-reef | Copyright C", "MIT grant").is_err());
        Ok(())
    }

    #[test]
    fn incomplete_scans_stop_packaging() {
        for report in [
            "",
            "Copyright (c) <year> <owner>",
            "Copyright <year> <owner>",
        ] {
            assert!(render(report, "", "").is_err());
        }
    }
}
