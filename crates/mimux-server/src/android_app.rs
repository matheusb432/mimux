//! `mimux-server android-app publish`, which `just android update` runs: makes a build of Mimux's
//! Android app the one this box's server offers phones to update themselves from.

use std::{collections::BTreeMap, path::PathBuf};

use anyhow::{Context as _, bail};
use clap::{Args, Subcommand};
use mimux_application::android_app::publish_android_app_release::{self, PublishAndroidAppRelease};
use mimux_infra::android_app_releases::AndroidAppReleaseDirectory;
use mimux_models::android_app::{AndroidAbi, AndroidVersionCode, AndroidVersionName};

#[derive(Subcommand, Debug)]
pub enum AndroidAppCommand {
    /// Offers this build to phones in place of the one the server offered, unless that one is
    /// newer.
    Publish(PublishArgs),
}

#[derive(Args, Debug)]
pub struct PublishArgs {
    /// The build's version name, such as `0.1.0+d1e815b52614`.
    #[arg(long)]
    version_name: String,
    /// The build's version code, which Android compares to tell a newer build.
    #[arg(long)]
    version_code: u32,
    /// The APK built for one ABI, as `ABI=PATH`, once for each ABI.
    #[arg(long = "apk", value_name = "ABI=PATH", required = true, value_parser = parse_apk)]
    apks: Vec<(AndroidAbi, PathBuf)>,
}

fn parse_apk(value: &str) -> anyhow::Result<(AndroidAbi, PathBuf)> {
    let (abi, path) = value
        .split_once('=')
        .context("an APK is given as ABI=PATH")?;
    Ok((abi.parse()?, PathBuf::from(path)))
}

pub(crate) async fn run(
    command: AndroidAppCommand,
    data_root: &crate::paths::DataRoot,
) -> anyhow::Result<()> {
    let AndroidAppCommand::Publish(arguments) = command;
    let mut apks = BTreeMap::new();
    for (abi, path) in arguments.apks {
        if apks.insert(abi, path).is_some() {
            bail!("the build names more than one APK for {abi}");
        }
    }
    let store = AndroidAppReleaseDirectory::new(data_root.android_app_releases());
    let release = publish_android_app_release::execute(
        PublishAndroidAppRelease {
            version_name: AndroidVersionName::new(arguments.version_name)?,
            version_code: AndroidVersionCode::new(arguments.version_code)?,
            apks,
        },
        &store,
    )
    .await?;
    let abis = release
        .apks()
        .map(|(abi, _)| abi.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    println!(
        "published {} (version code {}) for {abis} in {}",
        release.version_name(),
        release.version_code(),
        store.path().display()
    );
    Ok(())
}
