//! What an app reports through its items feed, and the project mimux files each item under.

use std::sync::Arc;

use thiserror::Error;

use super::{AppId, AppLink, AppPath};
use crate::{Project, ProjectId, ProjectStatus, agents::AgentTime};

/// How many items mimux keeps of one snapshot, the first in the app's order.
pub const APP_ITEMS_MAX: usize = 200;

/// Names an item within one snapshot: 1 to 128 bytes.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AppItemId(String);

impl AppItemId {
    pub const BYTES_MAX: usize = 128;

    pub fn try_new(value: String) -> Result<Self, AppItemTextError> {
        if (1..=Self::BYTES_MAX).contains(&value.len()) {
            Ok(Self(value))
        } else {
            Err(AppItemTextError::Id)
        }
    }
}

impl AsRef<str> for AppItemId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// An item's title: 1 to 200 characters on one line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppItemTitle(String);

impl AppItemTitle {
    pub const CHARS_MAX: usize = 200;

    pub fn try_new(value: String) -> Result<Self, AppItemTextError> {
        if is_line(&value, 1, Self::CHARS_MAX) {
            Ok(Self(value))
        } else {
            Err(AppItemTextError::Title)
        }
    }
}

impl AsRef<str> for AppItemTitle {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// What an item adds under its title: up to 300 characters on one line, empty for none.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AppItemDetail(String);

impl AppItemDetail {
    pub const CHARS_MAX: usize = 300;

    pub fn try_new(value: String) -> Result<Self, AppItemTextError> {
        if is_line(&value, 0, Self::CHARS_MAX) {
            Ok(Self(value))
        } else {
            Err(AppItemTextError::Detail)
        }
    }
}

impl AsRef<str> for AppItemDetail {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// The noun an app counts its items with, such as "round": 1 to 40 characters on one line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppItemNoun(String);

impl AppItemNoun {
    pub const CHARS_MAX: usize = 40;

    pub fn try_new(value: String) -> Result<Self, AppItemTextError> {
        if is_line(&value, 1, Self::CHARS_MAX) {
            Ok(Self(value))
        } else {
            Err(AppItemTextError::Noun)
        }
    }
}

impl AsRef<str> for AppItemNoun {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

fn is_line(value: &str, chars_min: usize, chars_max: usize) -> bool {
    (chars_min..=chars_max).contains(&value.chars().count()) && !value.chars().any(char::is_control)
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum AppItemTextError {
    #[error("an item ID is 1 to 128 bytes")]
    Id,
    #[error("an item title is 1 to 200 characters on one line")]
    Title,
    #[error("an item detail is up to 300 characters on one line")]
    Detail,
    #[error("a count label is 1 to 40 characters on one line")]
    Noun,
}

/// The nouns Home and Details count an app's waiting items with, as in "1 round waiting" and
/// "3 rounds need you".
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppItemCountLabel {
    pub one: AppItemNoun,
    pub other: AppItemNoun,
}

/// What an item wants from the user.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AppItemState {
    NeedsYou,
    Working,
    Done,
}

/// One thing an app reports, such as a round waiting for picks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppItem {
    pub id: AppItemId,
    pub title: AppItemTitle,
    pub detail: AppItemDetail,
    pub state: AppItemState,
    /// When the item entered its state, on the app's clock.
    pub since: Option<AgentTime>,
    /// The path the app files the item under, normalized; absent, or holding a `..` segment, it
    /// matches no project.
    pub path: Option<AppPath>,
    /// Where tapping the item opens the app.
    pub link: AppLink,
    /// The project mimux files the item under, which [`AppItems::match_projects`] decides;
    /// absent, the item goes under Other.
    pub project: Option<ProjectId>,
}

/// One snapshot of an app's items in its order of importance: at most [`APP_ITEMS_MAX`], each ID
/// once.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AppItems {
    items: Vec<AppItem>,
    count_label: Option<AppItemCountLabel>,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum AppItemsPushError {
    #[error("the snapshot already holds 200 items")]
    Full,
    #[error("an earlier item has the same ID")]
    RepeatedId,
}

impl AppItems {
    #[must_use]
    pub const fn new(count_label: Option<AppItemCountLabel>) -> Self {
        Self {
            items: Vec::new(),
            count_label,
        }
    }

    /// Appends `item` after the items already held.
    pub fn push(&mut self, item: AppItem) -> Result<(), AppItemsPushError> {
        if self.items.len() >= APP_ITEMS_MAX {
            return Err(AppItemsPushError::Full);
        }
        if self.items.iter().any(|held| held.id == item.id) {
            return Err(AppItemsPushError::RepeatedId);
        }
        self.items.push(item);
        Ok(())
    }

    #[must_use]
    pub fn as_slice(&self) -> &[AppItem] {
        &self.items
    }

    #[must_use]
    pub const fn count_label(&self) -> Option<&AppItemCountLabel> {
        self.count_label.as_ref()
    }

    /// Files each item under the project its path falls in.
    pub fn match_projects(&mut self, projects: &AppProjectPaths) {
        for item in &mut self.items {
            item.project = item
                .path
                .as_ref()
                .and_then(|path| projects.project_for(path))
                .cloned();
        }
    }

    #[must_use]
    pub fn counts(&self) -> AppItemCounts {
        let mut counts = AppItemCounts::default();
        for item in &self.items {
            match item.state {
                AppItemState::NeedsYou => counts.needs_you += 1,
                AppItemState::Working => counts.working += 1,
                AppItemState::Done => counts.done += 1,
            }
        }
        counts
    }
}

/// How many of an app's items are in each state.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AppItemCounts {
    pub needs_you: usize,
    pub working: usize,
    pub done: usize,
}

/// Active projects' paths, normalized as apps compare them, in the order that decides between
/// equal paths: Home's project order, then the catalog's.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AppProjectPaths(Vec<(ProjectId, AppPath)>);

impl AppProjectPaths {
    /// The active projects of `catalog` whose paths apps can compare, those in `home_order`
    /// first.
    #[must_use]
    pub fn new(catalog: &[Project], home_order: &[ProjectId]) -> Self {
        let active = catalog
            .iter()
            .filter(|project| project.status() == ProjectStatus::Active);
        Self(project_paths(active, home_order, |project| {
            project.id().clone()
        }))
    }

    /// The deepest project whose path is `path` or holds it; among equal paths, the first.
    #[must_use]
    pub fn project_for(&self, path: &AppPath) -> Option<&ProjectId> {
        deepest_holder(&self.0, path)
    }
}

/// What `describe` says of each of `projects` whose path apps can compare, beside that path, those
/// in `home_order` first and the rest in the order given.
pub(crate) fn project_paths<'a, T>(
    projects: impl Iterator<Item = &'a Project>,
    home_order: &[ProjectId],
    describe: impl Fn(&Project) -> T,
) -> Vec<(T, AppPath)> {
    let mut paths: Vec<_> = projects
        .filter_map(|project| {
            let path = AppPath::normalize(project.path().as_path().to_str()?).ok()?;
            Some((project, path))
        })
        .collect();
    paths.sort_by_key(|(project, _)| {
        home_order
            .iter()
            .position(|home| home == project.id())
            .unwrap_or(usize::MAX)
    });
    paths
        .into_iter()
        .map(|(project, path)| (describe(project), path))
        .collect()
}

/// What `paths` holds for the deepest path that is `path` or holds it; among equal paths, the
/// first.
pub(crate) fn deepest_holder<'a, T>(paths: &'a [(T, AppPath)], path: &AppPath) -> Option<&'a T> {
    let mut deepest: Option<&(T, AppPath)> = None;
    for candidate in paths.iter().filter(|(_, holder)| holder.contains(path)) {
        if deepest.is_none_or(|(_, deepest)| candidate.1.depth() > deepest.depth()) {
            deepest = Some(candidate);
        }
    }
    deepest.map(|(value, _)| value)
}

/// An app's mark: a PNG or an SVG of at most [`AppIcon::BYTES_MAX`], which clients show only as
/// an image so an SVG's scripts never run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppIcon {
    format: AppIconFormat,
    bytes: Arc<[u8]>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AppIconFormat {
    Png,
    Svg,
}

impl AppIconFormat {
    #[must_use]
    pub const fn media_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Svg => "image/svg+xml",
        }
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("an app icon is a PNG or an SVG of 1 byte to 64 KiB")]
pub struct AppIconError;

impl AppIcon {
    pub const BYTES_MAX: usize = 64 * 1024;
    const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

    pub fn try_new(format: AppIconFormat, bytes: Vec<u8>) -> Result<Self, AppIconError> {
        let is_icon = (1..=Self::BYTES_MAX).contains(&bytes.len())
            && (format != AppIconFormat::Png || bytes.starts_with(Self::PNG_SIGNATURE));
        if is_icon {
            Ok(Self {
                format,
                bytes: bytes.into(),
            })
        } else {
            Err(AppIconError)
        }
    }

    #[must_use]
    pub const fn format(&self) -> AppIconFormat {
        self.format
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Whether mimux follows an app's items feed.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AppFeedState {
    /// No connection has answered since the server started.
    Connecting,
    Following,
    /// The socket is missing, refuses, or the feed failed; mimux retries with backoff and never
    /// starts the app for it.
    Unreachable,
}

/// One app's items as mimux follows them, each filed under its project.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppFeed {
    pub app: AppId,
    pub state: AppFeedState,
    /// The last good icon the app served.
    pub icon: Option<AppIcon>,
    /// Empty unless following.
    pub items: AppItems,
}

/// What Home counts of one app's items, without the items.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppItemsSummary {
    pub app: AppId,
    pub state: AppFeedState,
    pub count_label: Option<AppItemCountLabel>,
    pub counts: AppItemCounts,
}

impl AppItemsSummary {
    #[must_use]
    pub fn new(feed: &AppFeed) -> Self {
        Self {
            app: feed.app.clone(),
            state: feed.state,
            count_label: feed.items.count_label().cloned(),
            counts: feed.items.counts(),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;
    use crate::{ProjectMuxSessionName, ProjectName, ProjectPath};

    fn project(id: &str, path: &str, status: ProjectStatus) -> Project {
        Project::new(
            ProjectId::try_new(id.to_owned()).unwrap(),
            ProjectName::try_new(id.to_owned()).unwrap(),
            ProjectMuxSessionName::try_new(id.to_lowercase()).unwrap(),
            ProjectPath::try_new(path.into()).unwrap(),
            None,
            status,
        )
    }

    fn id(value: &str) -> ProjectId {
        ProjectId::try_new(value.to_owned()).unwrap()
    }

    fn matched(projects: &AppProjectPaths, path: &str) -> Option<String> {
        let path = AppPath::normalize(path).ok()?;
        projects.project_for(&path).map(ToString::to_string)
    }

    #[test]
    fn items_fall_under_the_deepest_active_project_holding_their_path() {
        let catalog = [
            project("GA", "/home/ana/games", ProjectStatus::Active),
            project("BS", "/home/ana/games/birdsong/", ProjectStatus::Active),
            project(
                "PA",
                "/home/ana/games/birdsong/paused",
                ProjectStatus::PAUSED,
            ),
        ];
        let projects = AppProjectPaths::new(&catalog, &[]);
        for (path, expected) in [
            ("/home/ana/games", Some("GA")),
            ("/home/ana/games/", Some("GA")),
            ("/home/ana/games/kestrel", Some("GA")),
            ("/home/ana/games/birdsong", Some("BS")),
            ("/home/ana//games/./birdsong/sfx", Some("BS")),
            ("/home/ana/games/birdsong/paused/x", Some("BS")),
            ("/home/ana/games-old", None),
            ("/home/ana", None),
            ("/home/ana/games/birdsong/../x", None),
        ] {
            assert_eq!(matched(&projects, path).as_deref(), expected, "{path}");
        }
    }

    #[test]
    fn equal_paths_go_to_the_first_in_homes_order_then_the_catalogs() {
        let catalog = [
            project("AA", "/repo", ProjectStatus::Active),
            project("BB", "/repo/", ProjectStatus::Active),
            project("CC", "/repo", ProjectStatus::Active),
        ];
        let by_catalog = AppProjectPaths::new(&catalog, &[]);
        assert_eq!(matched(&by_catalog, "/repo/a").as_deref(), Some("AA"));
        let by_home = AppProjectPaths::new(&catalog, &[id("CC"), id("BB")]);
        assert_eq!(matched(&by_home, "/repo/a").as_deref(), Some("CC"));
    }

    fn item(id: &str, state: AppItemState, path: Option<&str>) -> AppItem {
        AppItem {
            id: AppItemId::try_new(id.to_owned()).unwrap(),
            title: AppItemTitle::try_new(format!("Item {id}")).unwrap(),
            detail: AppItemDetail::default(),
            state,
            since: None,
            path: path.map(|path| AppPath::normalize(path).unwrap()),
            link: AppLink::default(),
            project: None,
        }
    }

    #[test]
    fn a_snapshot_holds_each_id_once_up_to_its_bound_and_files_its_items() {
        let mut items = AppItems::new(None);
        items
            .push(item("a", AppItemState::NeedsYou, Some("/repo/a")))
            .unwrap();
        items.push(item("b", AppItemState::Done, None)).unwrap();
        assert_eq!(
            items.push(item("a", AppItemState::Working, None)),
            Err(AppItemsPushError::RepeatedId)
        );
        items.match_projects(&AppProjectPaths::new(
            &[project("RE", "/repo", ProjectStatus::Active)],
            &[],
        ));
        let projects: Vec<_> = items
            .as_slice()
            .iter()
            .map(|item| item.project.as_ref().map(ToString::to_string))
            .collect();
        assert_eq!(projects, [Some("RE".to_owned()), None]);
        assert_eq!(
            items.counts(),
            AppItemCounts {
                needs_you: 1,
                working: 0,
                done: 1
            }
        );

        let mut full = AppItems::new(None);
        for index in 0..APP_ITEMS_MAX {
            full.push(item(&index.to_string(), AppItemState::Done, None))
                .unwrap();
        }
        assert_eq!(
            full.push(item("last", AppItemState::Done, None)),
            Err(AppItemsPushError::Full)
        );
    }

    #[test]
    fn item_texts_are_bounded_single_lines() {
        assert!(AppItemId::try_new("a".repeat(128)).is_ok());
        assert!(AppItemId::try_new("a".repeat(129)).is_err());
        assert!(AppItemId::try_new(String::new()).is_err());
        assert!(AppItemTitle::try_new("é".repeat(200)).is_ok());
        assert!(AppItemTitle::try_new("é".repeat(201)).is_err());
        assert!(AppItemTitle::try_new("Two\nlines".to_owned()).is_err());
        assert!(AppItemTitle::try_new(String::new()).is_err());
        assert!(AppItemDetail::try_new(String::new()).is_ok());
        assert!(AppItemDetail::try_new("a".repeat(301)).is_err());
        assert!(AppItemNoun::try_new("round".to_owned()).is_ok());
        assert!(AppItemNoun::try_new("a".repeat(41)).is_err());
    }

    #[test]
    fn icons_are_bounded_images_whose_png_bytes_carry_its_signature() {
        let png = [AppIcon::PNG_SIGNATURE, b"rest"].concat();
        assert!(AppIcon::try_new(AppIconFormat::Png, png).is_ok());
        assert!(AppIcon::try_new(AppIconFormat::Png, b"<svg/>".to_vec()).is_err());
        assert!(AppIcon::try_new(AppIconFormat::Svg, b"<svg/>".to_vec()).is_ok());
        assert!(AppIcon::try_new(AppIconFormat::Svg, Vec::new()).is_err());
        assert!(AppIcon::try_new(AppIconFormat::Svg, vec![b' '; AppIcon::BYTES_MAX + 1]).is_err());
    }
}
