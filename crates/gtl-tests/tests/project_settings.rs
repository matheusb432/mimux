use anyhow::Result;

use crate::{common, support::cli_fixture::CliFixture};

const DEFAULTS: &str = "Project EX\nPush-all: included\nTag patterns: config.toml defaults\n";

#[test]
fn project_settings_change_push_all_and_the_tag_patterns_tag_bump_uses() -> Result<()> {
    let _server = common::ServerHarness::start(None, None)?;
    let project = CliFixture::managed("EX", "Example")?;
    assert_eq!(project.output(&["project", "settings", "ex"])?, DEFAULTS);
    let bump = ["tag", "bump", "Release", "--dry"];
    let default_bump = project.output(&bump)?;

    let changed = project.output(&[
        "project",
        "settings",
        "EX",
        "--push-all",
        "exclude",
        "--tag-pattern",
        "release=release-{major}.{minor}.{patch}",
        "--tag-pattern",
        "nightly=nightly-{major}.{minor}.{patch}",
        "--default-tag-pattern",
        "release",
        "--json",
    ])?;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&changed)?,
        serde_json::json!({
            "project_id": "EX",
            "excluded_from_push_all": true,
            "tag_patterns": {
                "default": "release",
                "patterns": {
                    "nightly": "nightly-{major}.{minor}.{patch}",
                    "release": "release-{major}.{minor}.{patch}",
                },
            },
        })
    );
    assert_eq!(
        project.output(&["project", "settings", "EX", "--push-all", "include"])?,
        "Project EX\nPush-all: included\nTag patterns:\n  nightly  nightly-{major}.{minor}.{patch}\n  release  release-{major}.{minor}.{patch} (default)\n"
    );
    let release_bump = project.output(&bump)?;
    assert!(release_bump.contains("release-"), "{release_bump}");

    assert_eq!(
        project.output(&["project", "settings", "EX", "--clear-tag-patterns"])?,
        DEFAULTS
    );
    assert_eq!(project.output(&bump)?, default_bump);
    Ok(())
}

#[test]
fn project_settings_refuse_unknown_projects_and_incoherent_tag_patterns() -> Result<()> {
    let _server = common::ServerHarness::start(None, None)?;
    let project = CliFixture::managed("EX", "Example")?;

    project.fails(
        &["project", "settings", "ZZ", "--push-all", "exclude"],
        3,
        &["project settings:"],
    );
    project.fails(
        &[
            "project",
            "settings",
            "EX",
            "--tag-pattern",
            "release=v{major}",
            "--default-tag-pattern",
            "nightly",
        ],
        2,
        &["default tag pattern `nightly` is not one of the configured patterns"],
    );
    project.fails(
        &[
            "project",
            "settings",
            "EX",
            "--tag-pattern",
            "release=v{major}",
            "--tag-pattern",
            "release=r{major}",
        ],
        2,
        &["each --tag-pattern needs its own name"],
    );
    assert_eq!(
        project.output(&["project", "settings", "EX"])?,
        DEFAULTS.to_owned()
    );
    Ok(())
}
