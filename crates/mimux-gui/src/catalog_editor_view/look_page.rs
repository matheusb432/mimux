//! The Look page: the color swatches over the icon grid, and for a project the color it inherits
//! and what its tabs name.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gtk4::prelude::*;
use mimux_gui::window_shell::catalog_editor::{
    CatalogEditorCommand, LookChoices, LookView, TabTitleChoice,
};
use mimux_models::{
    ProjectIcon,
    appearance_icons::AppearanceIcon,
    rgb_color::{RgbColor, preset_color::PresetColor},
};

use super::{CatalogEditorHandler, fields::ChoiceRow};
use crate::{
    look_picker::{
        color_swatches::{ColorSwatches, SwatchColors},
        icon_grid::IconGrid,
    },
    overlay_layer::OverlayLayer,
    stage_card::hint_wrap::HintWrap,
};

const SECTION_SPACING_PX: i32 = 12;
const COLORS_SPACING_PX: i32 = 24;

pub(super) struct LookPage {
    root: gtk4::Box,
    swatches: Rc<ColorSwatches>,
    icons: Rc<IconGrid>,
    /// Present for a project.
    project: Option<ProjectLookRows>,
}

struct ProjectLookRows {
    inherit: gtk4::Button,
    tab_title: ChoiceRow,
    tab_titles: Rc<RefCell<Vec<TabTitleChoice>>>,
}

impl LookPage {
    pub(super) fn new(
        choices: &LookChoices,
        layer: &OverlayLayer,
        handler: &CatalogEditorHandler,
    ) -> Self {
        let is_project = matches!(choices, LookChoices::Project { .. });
        let colored = Rc::clone(handler);
        let swatches = ColorSwatches::new(
            if is_project {
                SwatchColors::PresetsAndCustom
            } else {
                SwatchColors::Presets
            },
            move |color| colored(CatalogEditorCommand::Color(color.into())),
        );
        let picked = Rc::clone(handler);
        let picked = move |icon: AppearanceIcon| {
            if let Ok(icon) = ProjectIcon::try_new(icon.id().to_owned()) {
                picked(CatalogEditorCommand::Icon(icon));
            }
        };
        let icons = if is_project {
            IconGrid::new(AppearanceIcon::all(), picked)
        } else {
            IconGrid::new(AppearanceIcon::distinct(), picked)
        };
        // A card too narrow for both puts the button on a line of its own.
        let colors = HintWrap::new(COLORS_SPACING_PX, SECTION_SPACING_PX);
        colors.append(swatches.widget());
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(SECTION_SPACING_PX)
            .css_classes(["catalog-page"])
            .build();
        root.append(&colors);
        icons.widget().set_vexpand(true);
        root.append(icons.widget());
        let project = is_project.then(|| {
            let rows = ProjectLookRows::new(layer, handler);
            colors.append(&rows.inherit);
            root.append(rows.tab_title.widget());
            rows
        });
        Self {
            root,
            swatches,
            icons,
            project,
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub(super) fn show(&self, view: &LookView) {
        let color = RgbColor::from(view.color);
        let (taken_icons, taken_colors) = match &view.choices {
            LookChoices::Project { .. } => (HashMap::new(), HashMap::new()),
            LookChoices::Profile {
                taken_icons,
                taken_colors,
                ..
            } => (
                taken_icons
                    .iter()
                    .map(|(icon, name)| (AppearanceIcon::from(*icon), name.clone()))
                    .collect(),
                taken_colors
                    .iter()
                    .cloned()
                    .collect::<HashMap<PresetColor, String>>(),
            ),
        };
        self.swatches.show(color, &taken_colors);
        self.icons.show(
            AppearanceIcon::find_by_id(view.icon.as_str()),
            color,
            taken_icons,
        );
        if let (Some(rows), LookChoices::Project { .. }) = (&self.project, &view.choices) {
            rows.show(&view.choices, self);
        }
    }

    /// Scrolls to the chosen icon, as the page opens.
    pub(super) fn reset(&self) {
        self.icons.reset();
    }

    pub(super) fn focus(&self) {
        self.icons.focus_search();
    }

    pub(super) fn searching(&self) -> bool {
        self.icons.searching()
    }

    pub(super) fn clear_search(&self) {
        self.icons.clear_search();
    }

    /// Searches for `text`, as typing it does.
    pub(super) fn search(&self, text: &str) {
        self.icons.search(text);
    }

    /// Whether the focused field holds an edit that field can undo.
    pub(super) fn text_edited(&self) -> bool {
        self.icons.search_edited() || self.swatches.text_edited()
    }
}

impl ProjectLookRows {
    fn new(layer: &OverlayLayer, handler: &CatalogEditorHandler) -> Self {
        let inherit = super::fields::action_button("Use inherited color", "quiet");
        let inherited = Rc::clone(handler);
        inherit.connect_clicked(move |_| inherited(CatalogEditorCommand::InheritColor));
        let tab_titles: Rc<RefCell<Vec<TabTitleChoice>>> = Rc::default();
        let chosen = Rc::clone(handler);
        let offered = Rc::clone(&tab_titles);
        let tab_title = ChoiceRow::new(layer, "Tabs show", &[], move |position| {
            let title = offered.borrow().get(position).map(|choice| choice.title);
            if let Some(title) = title {
                chosen(CatalogEditorCommand::TabTitle(title));
            }
        });
        Self {
            inherit,
            tab_title,
            tab_titles,
        }
    }

    fn show(&self, choices: &LookChoices, page: &LookPage) {
        let LookChoices::Project {
            color_override,
            inherited_color,
            tab_title,
            tab_titles,
        } = choices
        else {
            return;
        };
        let own = color_override.is_some();
        if !own && self.inherit.has_focus() {
            page.focus();
        }
        self.inherit.set_sensitive(own);
        self.inherit.set_tooltip_text(Some(&if own {
            format!(
                "Go back to {inherited_color}, which the project gets without a color of its own"
            )
        } else {
            "The project has no color of its own".to_owned()
        }));
        self.tab_titles.replace(tab_titles.clone());
        self.tab_title.show(
            tab_titles
                .iter()
                .map(|choice| choice.label.to_owned())
                .collect(),
            tab_titles
                .iter()
                .position(|choice| choice.title == *tab_title),
        );
    }
}
