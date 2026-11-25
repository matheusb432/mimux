//! The card scenes of `mimux-gui dev-agents`: the session palette, the task picker, or the catalog
//! editor over the glass scenes' terminal in the session window's chrome, with the Agents column
//! closed, so the terminal alone lies beneath the card. The terminal blurs beneath the card as the
//! session window's does, and the card draws its tint for glass there; without a shader it stays
//! opaque.

use std::rc::{Rc, Weak};

use mimux_gui::window_shell::{
    ShellCommand,
    host_monogram::HostMonograms,
    palette::{PaletteCommand, PaletteView},
    task_picker::TaskPickerView,
};
use mimux_models::{
    HostSession, Profile, ProfileFileFilter, ProfileId, ProfileName, ProjectAppearance,
    ProjectColor, ProjectIcon, ProjectId, ProjectName, SessionName,
    profiles::appearance::ProfileAppearance,
    terminal_catalog::{TerminalCatalog, TerminalCatalogSession},
};

use super::catalog_editor;
use crate::{
    catalog_editor_view::{CatalogEditorHandlers, CatalogEditorOverlay},
    dev_tab_menu::INVENTED_HOST,
    dev_task_picker, glass_look,
    invocation::{DevCatalogEditorState, DevTaskPickerScene},
    overlay_layer::OverlayLayer,
    session_palette::SessionPalette,
    stage_card_glass::{CardBackdrop, StageCardGlass},
    task_picker_view::TaskPickerOverlay,
    terminal_surface::TerminalSurface,
};

/// Which card a scene opens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::dev_agents) enum CardKind {
    Palette,
    /// The palette on its Profiles page.
    PaletteProfiles,
    TaskPicker,
    /// The card that edits profiles and projects, in one of its states.
    CatalogEditor(DevCatalogEditorState),
}

/// A card over the stage with what it shows once opened.
pub(super) enum SceneCard {
    Palette(Rc<SessionPalette>, Box<PaletteView>),
    TaskPicker(Rc<TaskPickerOverlay>, Box<TaskPickerView>),
    CatalogEditor(Rc<CatalogEditorOverlay>, Box<catalog_editor::SceneEditor>),
}

impl SceneCard {
    /// The closed card of `kind` over `stage`, the terminal `surface` blurring beneath it.
    pub(super) fn new(
        kind: CardKind,
        (stage, layer): (&gtk4::Overlay, &OverlayLayer),
        surface: &Rc<TerminalSurface<()>>,
    ) -> anyhow::Result<Self> {
        let card = match kind {
            CardKind::Palette | CardKind::PaletteProfiles => {
                let palette = SessionPalette::new(Rc::new(|_| {}), INVENTED_HOST.to_owned());
                stage.add_overlay(palette.widget());
                palette
                    .glass()
                    .follow_backdrop(stage, glass_follower(surface));
                Self::Palette(palette, Box::new(palette_view(kind)?))
            }
            CardKind::CatalogEditor(shown) => {
                let editor = CatalogEditorOverlay::new(
                    layer,
                    CatalogEditorHandlers {
                        command: Rc::new(|_| {}),
                        choose_folder: Rc::new(|| {}),
                    },
                );
                stage.add_overlay(editor.widget());
                editor
                    .glass()
                    .follow_backdrop(stage, glass_follower(surface));
                Self::CatalogEditor(editor, Box::new(catalog_editor::editor(shown)?))
            }
            CardKind::TaskPicker => {
                let picker = TaskPickerOverlay::new(Rc::new(|_| {}));
                stage.add_overlay(picker.widget());
                picker
                    .glass()
                    .follow_backdrop(stage, glass_follower(surface));
                let view = dev_task_picker::picker_view(DevTaskPickerScene::Default)?;
                Self::TaskPicker(picker, Box::new(view))
            }
        };
        Ok(card)
    }

    /// Opens the card over a terminal, as the session window does.
    pub(super) fn open(&self) {
        match self {
            Self::Palette(palette, view) => {
                palette.show(Some(view), true, &HostMonograms::default());
            }
            Self::TaskPicker(picker, view) => {
                picker.show(Some(view), true);
            }
            Self::CatalogEditor(overlay, editor) => {
                overlay.show(Some(&editor.view), true);
                overlay.search(editor.searched);
            }
        }
    }

    /// Closes the card, as the session window does.
    pub(super) fn close(&self) {
        match self {
            Self::Palette(palette, _) => {
                palette.show(None, true, &HostMonograms::default());
            }
            Self::TaskPicker(picker, _) => {
                picker.show(None, true);
            }
            Self::CatalogEditor(overlay, _) => {
                overlay.show(None, true);
            }
        }
    }
}

/// Blurs the terminal beneath the card while the terminal alone lies beneath it.
fn glass_follower(
    surface: &Rc<TerminalSurface<()>>,
) -> impl Fn(&StageCardGlass, Option<CardBackdrop>) -> bool + 'static {
    let surface: Weak<TerminalSurface<()>> = Rc::downgrade(surface);
    move |glass, backdrop| {
        let Some(surface) = surface.upgrade() else {
            return false;
        };
        let pane = backdrop
            .filter(|_| surface.blurs_glass())
            .and_then(|backdrop| glass_look::card_glass(glass, surface.widget(), backdrop));
        surface.set_card_glass(glass.card_kind(), pane);
        pane.is_some()
    }
}

/// The palette as a fresh window opens it on invented sessions: Atlas's two running sessions
/// first, Orbit's on its own, Harbor's to start, and Quill's outside the profile, then the
/// window's commands; or, for [`CardKind::PaletteProfiles`], its invented profiles.
fn palette_view(kind: CardKind) -> anyhow::Result<PaletteView> {
    let session = |project: (&str, &str, &str, (u8, u8, u8)), name: &str, live, in_profile| {
        let (id, project_name, icon, (red, green, blue)) = project;
        anyhow::Ok(TerminalCatalogSession {
            project: ProjectId::try_new(id.to_owned())?,
            project_name: ProjectName::try_new(project_name.to_owned())?,
            session: HostSession::local(SessionName::try_new(name.to_owned())?),
            appearance: ProjectAppearance::with_inherited_color(
                ProjectIcon::try_new(icon.to_owned())?,
                ProjectColor::from_rgb(red, green, blue),
            ),
            live,
            in_profile,
            host_offer: false,
        })
    };
    let atlas = ("ATL", "Atlas", "compass", (0xe5, 0x60, 0x4f));
    let orbit = ("ORB", "Orbit", "orbit", (0x4d, 0xb6, 0xe6));
    let harbor = ("HAR", "Harbor", "anchor", (0x45, 0xc4, 0xa0));
    let quill = ("QUI", "Quill", "feather", (0xd8, 0xa6, 0x57));
    let catalog = TerminalCatalog {
        profiles: invented_profiles()?,
        sessions: vec![
            session(atlas, "atlas", true, true)?,
            session(atlas, "atlas-2", true, true)?,
            session(orbit, "orbit", true, true)?,
            session(harbor, "harbor", false, true)?,
            session(quill, "quill", true, false)?,
        ],
        remote_hosts: Vec::new(),
    };
    dev_task_picker::with_headless_shell(|shell, _| {
        shell.handle(ShellCommand::Catalog(catalog));
        if kind == CardKind::PaletteProfiles {
            shell.palette_command(PaletteCommand::NextPage);
        }
        shell
            .palette_view()
            .ok_or_else(|| anyhow::anyhow!("a fresh window shows no palette"))
    })
}

pub(super) fn invented_profiles() -> anyhow::Result<Vec<Profile>> {
    [
        (1, "Work", "compass", "#628ee8"),
        (2, "Writing", "feather", "#e6a23c"),
        (3, "Everything", "layers-3", "#9a7be8"),
    ]
    .into_iter()
    .map(|(id, name, icon, color)| {
        Ok(Profile::try_new(
            ProfileId::try_new(id)?,
            ProfileName::try_new(name.to_owned())?,
            [ProjectId::try_new("ATL".to_owned())?],
            ProfileFileFilter::ProfileProjects,
            ProfileAppearance::try_new(icon, color)?,
        )?)
    })
    .collect()
}
