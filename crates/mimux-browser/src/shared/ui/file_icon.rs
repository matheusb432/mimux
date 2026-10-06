//! Resolves filesystem names through a lazily loaded file-icon catalog.

use std::rc::Rc;

use leptos::prelude::*;
use mimux_models::FileIconTheme;

use super::lucide_icon::LucideIcon;

#[path = "file_icon/catalog.rs"]
mod catalog;
#[path = "file_icon/catalog_loader.rs"]
mod catalog_loader;

use catalog::FileIconCatalog;
use catalog_loader::{FileIconCatalogLoadError, load_file_icon_catalog};

type FileIconCatalogResource =
    LocalResource<Result<Option<Rc<FileIconCatalog>>, Rc<FileIconCatalogLoadError>>>;

/// Selects file or folder icon resolution and fallback behavior.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileIconKind {
    File,
    Folder,
}

impl FileIconKind {
    const fn default_asset_name(self) -> &'static str {
        match self {
            Self::File => "_file",
            Self::Folder => "_folder",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FileIconCatalogSource {
    Catppuccin,
    Material,
}

impl FileIconCatalogSource {
    const fn for_theme(theme: FileIconTheme) -> Self {
        match theme {
            FileIconTheme::CatppuccinLatte | FileIconTheme::CatppuccinMacchiato => Self::Catppuccin,
            FileIconTheme::Material => Self::Material,
        }
    }

    const fn catalog_id(self) -> &'static str {
        match self {
            Self::Catppuccin => "catppuccin-v1.26.0",
            Self::Material => "material-icon-theme-v5.38.1",
        }
    }

    const fn catalog_url(self) -> &'static str {
        match self {
            Self::Catppuccin => "/file-icons/catppuccin-v1.26.0/catalog.tsv",
            Self::Material => "/file-icons/material-icon-theme-v5.38.1/catalog.tsv",
        }
    }
}

const fn asset_path_prefix(theme: FileIconTheme) -> &'static str {
    match theme {
        FileIconTheme::CatppuccinLatte => "/file-icons/catppuccin-v1.26.0/latte",
        FileIconTheme::CatppuccinMacchiato => "/file-icons/catppuccin-v1.26.0/macchiato",
        FileIconTheme::Material => "/file-icons/material-icon-theme-v5.38.1/icons",
    }
}

#[derive(Clone, Copy)]
struct FileIconContext {
    theme: Signal<Option<FileIconTheme>>,
    requested: RwSignal<bool>,
    catalog: FileIconCatalogResource,
}

/// Provides one application-lifetime catalog resource, gated by the first rendered file icon.
pub(crate) fn provide_file_icon_assets(theme: Signal<Option<FileIconTheme>>) {
    let requested = RwSignal::new(false);
    let catalog_source = Memo::new(move |_| theme.get().map(FileIconCatalogSource::for_theme));
    let catalog = LocalResource::new(move || {
        let requested = requested.get();
        let catalog_source = catalog_source.get();
        async move {
            let Some(catalog_source) = requested.then_some(catalog_source).flatten() else {
                return Ok(None);
            };
            load_file_icon_catalog(catalog_source.catalog_url(), catalog_source.catalog_id())
                .await
                .map(Some)
        }
    });
    provide_context(FileIconContext {
        theme,
        requested,
        catalog,
    });
}

/// Renders the selected filesystem icon, falling back to Lucide while loading or on failure.
#[component]
pub fn FileIcon(#[prop(into)] label: String, kind: FileIconKind, size: u8) -> impl IntoView {
    let context = expect_context::<FileIconContext>();
    if !context.requested.get_untracked() {
        context.requested.set(true);
    }
    let label = label.into_boxed_str();
    let failed_asset_path = RwSignal::<Option<String>>::new(None);

    move || {
        let fallback = |asset_name: &str| {
            let fallback =
                view! { <FileIconFallback kind size asset_name=asset_name.to_owned() /> };
            fallback.into_any()
        };
        let Some(theme) = context.theme.get() else {
            return fallback(kind.default_asset_name());
        };
        let catalog_source = FileIconCatalogSource::for_theme(theme);
        let Some(Ok(Some(catalog))) = context.catalog.get() else {
            return fallback(kind.default_asset_name());
        };
        if catalog.catalog_id() != catalog_source.catalog_id() {
            return fallback(kind.default_asset_name());
        }

        let asset_name = catalog.asset_name(&label, kind).to_owned();
        let asset_path = format!("{}/{asset_name}.svg", asset_path_prefix(theme));
        if failed_asset_path.with(|failed| failed.as_deref() == Some(asset_path.as_str())) {
            return fallback(&asset_name);
        }
        let failed_path = asset_path.clone();

        view! {
            <img
                src=asset_path
                width=size
                height=size
                alt=""
                draggable="false"
                loading="lazy"
                decoding="async"
                class="ui-file-icon"
                data-file-icon=asset_name
                data-file-icon-theme=theme.as_str()
                on:error=move |_| failed_asset_path.set(Some(failed_path.clone()))
            />
        }
        .into_any()
    }
}

#[component]
fn FileIconFallback(kind: FileIconKind, size: u8, asset_name: String) -> impl IntoView {
    let icon = match kind {
        FileIconKind::File => icondata::LuFile,
        FileIconKind::Folder => icondata::LuFolder,
    };

    view! {
        <span data-file-icon-fallback=asset_name>
            <LucideIcon icon size />
        </span>
    }
}
