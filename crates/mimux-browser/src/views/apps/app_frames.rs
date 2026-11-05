//! Which app frames stay mounted on this page, and where each one last was.

use leptos::prelude::*;
use mimux_models::{
    HostSession,
    apps::{AppId, AppLink},
};

/// Frames kept mounted at once, which bounds grants, event streams and the browser's memory.
const APP_FRAMES_MOUNTED_MAX: usize = 4;
/// Frames whose last link is remembered after they unmount.
const APP_FRAME_LINKS_MAX: usize = 64;

/// Names one place an app is framed.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AppFrameKey {
    /// The app's tab in one workspace context.
    Workspace { context: HostSession, app: AppId },
    /// The app's standalone screen.
    Screen(AppId),
}

#[derive(Debug, Default)]
pub(crate) struct MountedAppFrames {
    /// The most recently shown first.
    mounted: Vec<AppFrameKey>,
    /// The most recently reported first, kept after a frame unmounts so it remounts there.
    links: Vec<(AppFrameKey, AppLink)>,
}

impl MountedAppFrames {
    /// Mounts the frame or keeps it mounted as the most recently shown, unmounting the least
    /// recently shown beyond the bound. Returns whether anything changed.
    pub(crate) fn show(&mut self, key: &AppFrameKey) -> bool {
        if self.mounted.first() == Some(key) {
            return false;
        }
        self.mounted.retain(|mounted| mounted != key);
        self.mounted.insert(0, key.clone());
        self.mounted.truncate(APP_FRAMES_MOUNTED_MAX);
        true
    }

    pub(crate) fn is_mounted(&self, key: &AppFrameKey) -> bool {
        self.mounted.contains(key)
    }

    /// Unmounts a frame whose place went away. Returns whether it was mounted.
    pub(crate) fn unmount(&mut self, key: &AppFrameKey) -> bool {
        let mounted = self.mounted.len();
        self.mounted.retain(|frame| frame != key);
        self.mounted.len() != mounted
    }

    pub(crate) fn note_link(&mut self, key: &AppFrameKey, link: AppLink) {
        self.links.retain(|(noted, _)| noted != key);
        self.links.insert(0, (key.clone(), link));
        self.links.truncate(APP_FRAME_LINKS_MAX);
    }

    pub(crate) fn link(&self, key: &AppFrameKey) -> Option<&AppLink> {
        self.links
            .iter()
            .find(|(noted, _)| noted == key)
            .map(|(_, link)| link)
    }
}

/// The page-wide owner of mounted app frames.
#[derive(Clone, Copy)]
pub(crate) struct AppFrames(RwSignal<MountedAppFrames>);

impl AppFrames {
    pub(crate) fn provide() -> Self {
        let frames = Self(RwSignal::new(MountedAppFrames::default()));
        provide_context(frames);
        frames
    }

    pub(crate) fn expect() -> Self {
        expect_context()
    }

    pub(crate) fn show(self, key: &AppFrameKey) {
        self.0.maybe_update(|frames| frames.show(key));
    }

    pub(crate) fn unmount(self, key: &AppFrameKey) {
        self.0.maybe_update(|frames| frames.unmount(key));
    }

    pub(crate) fn is_mounted(self, key: &AppFrameKey) -> bool {
        self.0.with(|frames| frames.is_mounted(key))
    }

    /// Records where the frame is without notifying anyone: only later reads need it.
    pub(crate) fn note_link(self, key: &AppFrameKey, link: AppLink) {
        self.0
            .update_untracked(|frames| frames.note_link(key, link));
    }

    pub(crate) fn link(self, key: &AppFrameKey) -> Option<AppLink> {
        self.0.with_untracked(|frames| frames.link(key).cloned())
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::SessionName;

    use super::*;

    fn tab(context: &str) -> AppFrameKey {
        AppFrameKey::Workspace {
            context: HostSession::local(SessionName::try_new(context.to_owned()).unwrap()),
            app: AppId::try_new("heron".to_owned()).unwrap(),
        }
    }

    #[test]
    fn showing_a_fifth_frame_unmounts_the_least_recently_shown() {
        let mut frames = MountedAppFrames::default();
        for context in ["a", "b", "c", "d"] {
            assert!(frames.show(&tab(context)));
        }
        assert!(!frames.show(&tab("d")), "the frame shown last stays first");
        assert!(
            frames.show(&tab("a")),
            "showing again makes it the most recent"
        );
        assert!(frames.show(&tab("e")));
        assert!(!frames.is_mounted(&tab("b")), "b was shown least recently");
        for context in ["a", "c", "d", "e"] {
            assert!(frames.is_mounted(&tab(context)), "{context}");
        }

        let screen = AppFrameKey::Screen(AppId::try_new("heron".to_owned()).unwrap());
        frames.show(&screen);
        assert!(
            !frames.is_mounted(&tab("c")),
            "the screen counts toward the bound"
        );
        assert!(frames.unmount(&screen));
        assert!(!frames.unmount(&screen));
        assert!(!frames.is_mounted(&screen));
    }

    #[test]
    fn a_frames_last_link_outlives_its_mount() {
        let mut frames = MountedAppFrames::default();
        let link = AppLink::try_new("rounds/dawn/2/".to_owned()).unwrap();
        frames.show(&tab("a"));
        frames.note_link(&tab("a"), AppLink::default());
        frames.note_link(&tab("a"), link.clone());
        frames.unmount(&tab("a"));
        assert_eq!(frames.link(&tab("a")), Some(&link));
        assert_eq!(frames.link(&tab("b")), None);
    }
}
