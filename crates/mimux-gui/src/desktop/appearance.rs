//! The in-process appearance editor: what an appearance panel in the window uses to read the
//! appearance, preview a draft in every window of the port, save it, and revert it, as settings
//! pickers do through the settings bus but without it.
//!
//! The editor previews under its own [`PreviewOwner`], so it takes turns with the other window's
//! editor and settings pickers. Its previews last until it saves or reverts them, until it is
//! dropped, which reverts a preview it holds, or until the window closes, which restores the saved
//! choices. The desktop publishes
//! every change of the [`AppearanceState`] to it.
//!
//! The editor also sets the tab title mode, the server's setting every client shares, which
//! applies at once and keeps no draft.

pub(super) mod change_watch;
pub(super) mod shared;

use mimux_models::{
    TerminalTabTitleMode,
    ghostty::{Appearance, InheritedAppearance, PreviewOwner},
};
use mimux_wire::ghostty::State;
use tokio::sync::{mpsc, oneshot, watch};

/// Requests waiting for the desktop; an editor waits for each answer, so one or two wait at most.
const REQUEST_CAPACITY: usize = 8;

/// The window's end: reads the published state and asks the desktop for changes. Clones share
/// the desktop's end, which treats the editor as dropped once every clone is.
#[derive(Clone)]
pub struct AppearanceEditor {
    requests: mpsc::Sender<AppearanceRequest>,
    state: watch::Receiver<AppearanceState>,
}

/// The appearance as the desktop last published it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppearanceState {
    /// The choices the windows show: a preview's, or the saved ones without a preview.
    pub appearance: Appearance,
    /// Persisted choices beneath any preview.
    pub saved: Appearance,
    /// What the user's Ghostty configuration resolves to without the choices.
    pub inherited: InheritedAppearance,
    pub preview: AppearancePreview,
    /// What session tabs show, as the server last reported it.
    pub tab_title_mode: TerminalTabTitleMode,
}

/// Whose choices the windows show.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppearancePreview {
    /// The saved choices.
    Saved,
    /// This editor's draft.
    Editor,
    /// Another window's or a settings picker's draft; the editor cannot preview, save, or revert
    /// until it saves or reverts, or its window or picker process ends.
    OtherEditor,
}

#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum AppearanceEditError {
    #[error("the desktop stopped")]
    Stopped,
    /// The desktop could not do what the editor asked, such as while a picker previews.
    #[error("{0}")]
    Failed(String),
}

/// The desktop's end: the editor's requests, its preview owner, and where its state goes.
pub(super) struct AppearanceRequests {
    receiver: mpsc::Receiver<AppearanceRequest>,
    state: watch::Sender<AppearanceState>,
    owner: PreviewOwner,
}

pub(super) struct AppearanceRequest {
    pub(super) kind: AppearanceRequestKind,
    pub(super) reply: oneshot::Sender<Result<(), String>>,
}

pub(super) enum AppearanceRequestKind {
    /// Reads the Ghostty configuration's values again.
    Refresh,
    Preview(Appearance),
    /// Previews the draft and saves it.
    Save(Appearance),
    Revert,
    TabTitle(TerminalTabTitleMode),
}

/// An editor previewing as `owner` and the desktop's end, starting from the desktop's `state`.
pub(super) fn channel(
    owner: PreviewOwner,
    state: &State,
    saved: &Appearance,
) -> (AppearanceEditor, AppearanceRequests) {
    let (sender, receiver) = mpsc::channel(REQUEST_CAPACITY);
    let (state_sender, state_receiver) =
        watch::channel(AppearanceState::from_desktop(state, owner, saved));
    (
        AppearanceEditor {
            requests: sender,
            state: state_receiver,
        },
        AppearanceRequests {
            receiver,
            state: state_sender,
            owner,
        },
    )
}

impl AppearanceEditor {
    /// An editor showing `state` whose requests a stand-in desktop on `runtime` accepts without
    /// changing anything; development windows draw the Appearance panel with it.
    #[must_use]
    pub fn detached(state: AppearanceState, runtime: &tokio::runtime::Handle) -> Self {
        let (requests, mut receiver) = mpsc::channel::<AppearanceRequest>(REQUEST_CAPACITY);
        let (published, state) = watch::channel(state);
        runtime.spawn(async move {
            // Keeps the state published for as long as the editor asks.
            let _published = published;
            while let Some(request) = receiver.recv().await {
                // The editor may have stopped waiting for the reply.
                let _ = request.reply.send(Ok(()));
            }
        });
        Self { requests, state }
    }

    /// The state the desktop last published.
    #[must_use]
    pub fn state(&self) -> AppearanceState {
        self.state.borrow().clone()
    }

    /// Waits until the desktop publishes a state this editor has not seen and returns it.
    pub async fn changed(&mut self) -> Result<AppearanceState, AppearanceEditError> {
        self.state
            .changed()
            .await
            .map_err(|_| AppearanceEditError::Stopped)?;
        Ok(self.state.borrow_and_update().clone())
    }

    /// Reads the Ghostty configuration's values again, as after the user edited it. Every other
    /// request reads them too.
    pub async fn refresh(&self) -> Result<(), AppearanceEditError> {
        self.request(AppearanceRequestKind::Refresh).await
    }

    /// Shows `draft` in every window of the port until the editor saves or reverts it.
    pub async fn preview(&self, draft: Appearance) -> Result<(), AppearanceEditError> {
        self.request(AppearanceRequestKind::Preview(draft)).await
    }

    /// Shows `draft` and keeps it as the saved choices.
    pub async fn save(&self, draft: Appearance) -> Result<(), AppearanceEditError> {
        self.request(AppearanceRequestKind::Save(draft)).await
    }

    /// Ends this editor's preview and shows the saved choices.
    pub async fn revert(&self) -> Result<(), AppearanceEditError> {
        self.request(AppearanceRequestKind::Revert).await
    }

    /// Sets what session tabs show for every client; the state follows once the server reports
    /// the new mode.
    pub async fn set_tab_title_mode(
        &self,
        mode: TerminalTabTitleMode,
    ) -> Result<(), AppearanceEditError> {
        self.request(AppearanceRequestKind::TabTitle(mode)).await
    }

    async fn request(&self, kind: AppearanceRequestKind) -> Result<(), AppearanceEditError> {
        let (reply, answer) = oneshot::channel();
        self.requests
            .send(AppearanceRequest { kind, reply })
            .await
            .map_err(|_| AppearanceEditError::Stopped)?;
        answer
            .await
            .map_err(|_| AppearanceEditError::Stopped)?
            .map_err(AppearanceEditError::Failed)
    }
}

/// The desktop's end of an editor whose desktop has not started, as in a window that started
/// without its server: until a desktop adopts it with
/// [`DesktopTask::adopt_appearance_editor`](super::DesktopTask::adopt_appearance_editor), the
/// editor shows the state it started with and its requests fail.
pub struct AwaitingAppearanceRequests(pub(super) AppearanceRequests);

/// An editor showing `state`, previewing as `owner`, whose desktop starts later.
#[must_use]
pub fn awaiting_desktop(
    owner: PreviewOwner,
    state: AppearanceState,
) -> (AppearanceEditor, AwaitingAppearanceRequests) {
    let (sender, receiver) = mpsc::channel(REQUEST_CAPACITY);
    let (state_sender, state_receiver) = watch::channel(state);
    (
        AppearanceEditor {
            requests: sender,
            state: state_receiver,
        },
        AwaitingAppearanceRequests(AppearanceRequests {
            receiver,
            state: state_sender,
            owner,
        }),
    )
}

impl AwaitingAppearanceRequests {
    /// Answers the editor's next request with `reason` as its failure; `false` once the editor
    /// is gone.
    pub async fn refuse_next(&mut self, reason: &str) -> bool {
        match self.0.next().await {
            Some(request) => {
                // The editor may have stopped waiting for the reply.
                let _ = request.reply.send(Err(reason.to_owned()));
                true
            }
            None => false,
        }
    }
}

impl AppearanceRequests {
    /// The editor's next request; `None` once the editor is gone.
    pub(super) async fn next(&mut self) -> Option<AppearanceRequest> {
        self.receiver.recv().await
    }

    /// Tells the editor about the desktop's `state` when its appearance part changed.
    pub(super) fn publish(&self, state: &State, saved: &Appearance) {
        let next = AppearanceState::from_desktop(state, self.owner, saved);
        self.state.send_if_modified(|current| {
            let changed = *current != next;
            if changed {
                *current = next;
            }
            changed
        });
    }
}

impl AppearanceState {
    fn from_desktop(state: &State, editor: PreviewOwner, saved: &Appearance) -> Self {
        let preview = if !state.previewing {
            AppearancePreview::Saved
        } else if state.preview_owner == Some(*editor.as_ref()) {
            AppearancePreview::Editor
        } else {
            AppearancePreview::OtherEditor
        };
        Self {
            appearance: state.appearance.clone(),
            saved: saved.clone(),
            inherited: state.inherited.clone(),
            preview,
            tab_title_mode: state.tab_title_mode,
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::ghostty::{FontSize, WindowAppearance};
    use mimux_wire::ghostty::Catalog;

    use super::*;

    fn state(previewing: bool, preview_owner: Option<u32>) -> State {
        State {
            schema_version: 1,
            profile: 1,
            catalog: Catalog::default(),
            tabs: Vec::new(),
            stopped: Vec::new(),
            connected: true,
            message: String::new(),
            appearance: Appearance::uniform(WindowAppearance {
                font_size: Some(FontSize::try_new(18).unwrap()),
                ..WindowAppearance::default()
            }),
            inherited: InheritedAppearance {
                font: None,
                font_size_points: 12,
                theme: None,
                padding_points: 2,
                opacity_percent: 100,
                shaders: Vec::new(),
                animate: mimux_models::ghostty::config::CustomShaderAnimation::Focused,
                shader_fps: mimux_models::ghostty::config::ShaderFrameRate::default(),
            },
            previewing,
            preview_owner,
            tab_title_mode: TerminalTabTitleMode::default(),
            remote_tabs: Vec::new(),
            remote_stopped: Vec::new(),
            offline_hosts: Vec::new(),
        }
    }

    fn owner() -> PreviewOwner {
        PreviewOwner::try_new(41).unwrap()
    }

    #[tokio::test]
    async fn the_editor_learns_whose_preview_the_windows_show_once_per_change() {
        let (mut editor, requests) =
            channel(owner(), &state(false, None), &state(false, None).appearance);
        assert_eq!(editor.state().preview, AppearancePreview::Saved);
        assert_eq!(
            editor.state().appearance.main.font_size,
            Some(FontSize::try_new(18).unwrap())
        );

        for (previewing, preview_owner, expected) in [
            (true, Some(41), AppearancePreview::Editor),
            (true, Some(7), AppearancePreview::OtherEditor),
            (false, None, AppearancePreview::Saved),
        ] {
            requests.publish(
                &state(previewing, preview_owner),
                &state(false, None).appearance,
            );
            assert_eq!(editor.changed().await.unwrap().preview, expected);
        }
        requests.publish(&state(false, None), &state(false, None).appearance);
        assert!(!editor.state.has_changed().unwrap());
        drop(requests);
        assert_eq!(editor.changed().await, Err(AppearanceEditError::Stopped));
    }

    /// Answers every request until the editor is gone as a desktop where a picker previews
    /// would, refusing reverts, and names the requests.
    async fn refuse_reverting(mut requests: AppearanceRequests) -> Vec<&'static str> {
        let mut kinds = Vec::new();
        while let Some(request) = requests.next().await {
            let (kind, answer) = match request.kind {
                AppearanceRequestKind::Refresh => ("refresh", Ok(())),
                AppearanceRequestKind::Preview(_) => ("preview", Ok(())),
                AppearanceRequestKind::Save(_) => ("save", Ok(())),
                AppearanceRequestKind::Revert => (
                    "revert",
                    Err("another window or settings picker is previewing".to_owned()),
                ),
                AppearanceRequestKind::TabTitle(_) => ("tab title", Ok(())),
            };
            request.reply.send(answer).unwrap();
            kinds.push(kind);
        }
        kinds
    }

    #[tokio::test]
    async fn requests_reach_the_desktop_and_return_its_answer() {
        let (editor, requests) =
            channel(owner(), &state(false, None), &state(false, None).appearance);
        let desktop = tokio::spawn(refuse_reverting(requests));
        editor.refresh().await.unwrap();
        editor.preview(Appearance::default()).await.unwrap();
        editor.save(Appearance::default()).await.unwrap();
        assert_eq!(
            editor.revert().await,
            Err(AppearanceEditError::Failed(
                "another window or settings picker is previewing".to_owned()
            ))
        );
        let clone = editor.clone();
        drop(editor);
        clone
            .set_tab_title_mode(TerminalTabTitleMode::Terminal)
            .await
            .unwrap();
        drop(clone);
        assert_eq!(
            desktop.await.unwrap(),
            ["refresh", "preview", "save", "revert", "tab title"]
        );
    }
}
