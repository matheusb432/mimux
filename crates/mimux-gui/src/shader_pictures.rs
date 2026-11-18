//! Pictures of catalog shaders for the Appearance panel's strip and role rows, which the window's
//! [shader workshop](ShaderWorkshop) draws over invented terminal text in the window's font and
//! colors. They stay on disk in the user's cache directory by the shader file's identity and that
//! style, so a later strip shows them at once, and in memory for the window's life, the most
//! recently asked [`PICTURES_KEPT_MAX`].

use std::{
    cell::{Cell, RefCell},
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash as _, Hasher as _},
    io,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::UNIX_EPOCH,
};

use gtk4::{gdk, gio, glib, prelude::TextureExt as _};
use mimux_models::ghostty::{ShaderPath, config::GhosttyConfig};

use crate::shader_workshop::{ShaderPicture, ShaderWorkshop, WorkshopError};

/// Pictures held in memory at most.
const PICTURES_KEPT_MAX: usize = 64;
/// Pictures kept on disk at most; writing more removes the oldest.
const PICTURE_FILES_MAX: usize = 256;
/// Changes when pictures draw differently, so older files go unused.
const PICTURE_FORMAT: u32 = 1;

/// A shader's picture as the window holds it.
#[derive(Clone, Debug)]
enum Held {
    Waiting,
    Ready(gdk::Texture),
    /// The workshop could not draw it, as for a shader its driver rejects.
    Missing,
}

pub(crate) struct ShaderPictures {
    this: Weak<Self>,
    workshop: Rc<ShaderWorkshop>,
    /// Most recently asked last.
    held: RefCell<Vec<(ShaderPath, Held)>>,
    /// Digests the font and colors pictures draw with.
    style: Cell<u64>,
    directory: Option<PathBuf>,
    listeners: RefCell<Vec<Box<dyn Fn()>>>,
}

impl ShaderPictures {
    pub(crate) fn new(workshop: Rc<ShaderWorkshop>) -> Rc<Self> {
        Rc::new_cyclic(|this| Self {
            this: this.clone(),
            workshop,
            held: RefCell::default(),
            style: Cell::new(0),
            directory: Some(glib::user_cache_dir().join("mimux").join("shader-pictures")),
            listeners: RefCell::default(),
        })
    }

    /// Runs `changed` whenever a picture arrives.
    pub(crate) fn connect_changed(&self, changed: impl Fn() + 'static) {
        self.listeners.borrow_mut().push(Box::new(changed));
    }

    /// Draws pictures in `config`'s font and colors from now on, dropping those drawn in another.
    pub(crate) fn set_style(&self, config: &GhosttyConfig) {
        let style = picture_style(config);
        if self.style.replace(style) != style {
            self.held.borrow_mut().clear();
            self.workshop.configuration_changed();
            self.notify();
        }
    }

    /// The picture of the shader file at `path`, once the disk or the workshop gave it; asks for
    /// it otherwise, and [`Self::connect_changed`]'s listeners hear when it arrives.
    pub(crate) fn picture(&self, path: &ShaderPath) -> Option<gdk::Texture> {
        let mut held = self.held.borrow_mut();
        if let Some(position) = held.iter().position(|(held_path, _)| held_path == path) {
            let entry = held.remove(position);
            let picture = match &entry.1 {
                Held::Ready(texture) => Some(texture.clone()),
                Held::Waiting | Held::Missing => None,
            };
            held.push(entry);
            return picture;
        }
        if held.len() >= PICTURES_KEPT_MAX {
            held.remove(0);
        }
        held.push((path.clone(), Held::Waiting));
        drop(held);
        glib::spawn_future_local(fetch(
            self.this.clone(),
            path.clone(),
            self.style.get(),
            self.directory.clone(),
        ));
        None
    }

    /// Holds what the workshop `drawn` for `path` in `style`, keeping a picture in `file`.
    fn arrived(
        &self,
        path: &ShaderPath,
        style: u64,
        file: Option<PathBuf>,
        drawn: Result<ShaderPicture, WorkshopError>,
    ) {
        match drawn {
            Ok(picture) => {
                let texture = texture(&picture);
                if let Some(file) = file {
                    write_picture(file, &texture);
                }
                self.settle(path, style, Held::Ready(texture));
            }
            Err(WorkshopError::Dropped) => self.forget(path, style),
            Err(error) => {
                eprintln!("no picture of `{}`: {error}", path.as_ref().display());
                self.settle(path, style, Held::Missing);
            }
        }
    }

    /// Holds `picture` for `path` unless the style changed since it was asked.
    fn settle(&self, path: &ShaderPath, style: u64, picture: Held) {
        if self.style.get() != style {
            return;
        }
        if let Some(entry) = self
            .held
            .borrow_mut()
            .iter_mut()
            .find(|(held_path, _)| held_path == path)
        {
            entry.1 = picture;
        }
        self.notify();
    }

    /// Forgets the picture of `path` the workshop dropped, so the next ask tries again.
    fn forget(&self, path: &ShaderPath, style: u64) {
        if self.style.get() == style {
            self.held
                .borrow_mut()
                .retain(|(held_path, _)| held_path != path);
        }
    }

    fn notify(&self) {
        for listener in self.listeners.borrow().iter() {
            listener();
        }
    }
}

/// Reads the picture of `path` in `style` from `directory`, or asks the workshop to draw it.
async fn fetch(
    pictures: Weak<ShaderPictures>,
    path: ShaderPath,
    style: u64,
    directory: Option<PathBuf>,
) {
    let file = picture_file(directory.as_deref(), &path, style).await;
    let from_disk = match &file {
        Some(file) => read_picture(file.clone()).await,
        None => None,
    };
    let Some(held) = pictures.upgrade() else {
        return;
    };
    if let Some(texture) = from_disk {
        held.settle(&path, style, Held::Ready(texture));
        return;
    }
    let answer = held.workshop.picture(path.clone());
    drop(held);
    let drawn = answer.await.unwrap_or(Err(WorkshopError::Dropped));
    if let Some(held) = pictures.upgrade() {
        held.arrived(&path, style, file, drawn);
    }
}

/// Digests what a picture shows of `config`: its font and colors.
fn picture_style(config: &GhosttyConfig) -> u64 {
    let mut digest = DefaultHasher::new();
    format!(
        "{:?} {:?} {:?} {:?} {:?} {:?}",
        config.font_family,
        config.font_size,
        config.background,
        config.foreground,
        config.palette,
        config.cursor_color
    )
    .hash(&mut digest);
    digest.finish()
}

/// Where the picture of `path` in `style` stays on disk, named by the file's identity: its
/// path, length, and modification time.
async fn picture_file(directory: Option<&Path>, path: &ShaderPath, style: u64) -> Option<PathBuf> {
    let directory = directory?.to_owned();
    let shader = path.as_ref().to_owned();
    gio::spawn_blocking(move || {
        let metadata = fs::metadata(&shader).ok()?;
        let modified = metadata
            .modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos();
        let mut digest = DefaultHasher::new();
        (PICTURE_FORMAT, &shader, metadata.len(), modified, style).hash(&mut digest);
        Some(directory.join(format!("{:016x}.png", digest.finish())))
    })
    .await
    .ok()
    .flatten()
}

async fn read_picture(file: PathBuf) -> Option<gdk::Texture> {
    let bytes = gio::spawn_blocking(move || fs::read(file).ok())
        .await
        .ok()
        .flatten()?;
    gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok()
}

fn texture(picture: &ShaderPicture) -> gdk::Texture {
    let stride = usize::try_from(picture.width).unwrap_or(0) * 4;
    gdk::MemoryTexture::new(
        i32::try_from(picture.width).unwrap_or(0),
        i32::try_from(picture.height).unwrap_or(0),
        gdk::MemoryFormat::R8g8b8a8Premultiplied,
        &glib::Bytes::from(&picture.bytes),
        stride,
    )
    .into()
}

/// Writes `texture` to `file` off the GTK thread, then removes the oldest pictures past
/// [`PICTURE_FILES_MAX`].
fn write_picture(file: PathBuf, texture: &gdk::Texture) {
    let bytes = texture.save_to_png_bytes();
    gio::spawn_blocking(move || {
        if let Err(error) = write_and_prune(&file, &bytes) {
            eprintln!("keeping a shader's picture failed: {error}");
        }
    });
}

fn write_and_prune(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let Some(directory) = file.parent() else {
        return Ok(());
    };
    fs::create_dir_all(directory)?;
    mimux_gui::atomic_write::replace(file, bytes)?;
    let mut pictures: Vec<(std::time::SystemTime, PathBuf)> = fs::read_dir(directory)?
        .flatten()
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    if pictures.len() > PICTURE_FILES_MAX {
        pictures.sort();
        for (_, oldest) in &pictures[..pictures.len() - PICTURE_FILES_MAX] {
            let _ = fs::remove_file(oldest);
        }
    }
    Ok(())
}
