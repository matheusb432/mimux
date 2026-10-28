//! Font discovery through the system fontconfig library.
//!
//! Queries match Ghostty 1.3.1's `src/font/discovery.zig` (see `LICENSE-GHOSTTY`):
//! every query asks for monospace spacing, and results come from `FcFontSort` so a
//! family request always yields fontconfig's best substitute first.

use std::{
    ffi::{CStr, CString, OsStr, c_char, c_int},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    ptr::{self, NonNull},
};

use fontconfig_sys::constants;
use thiserror::Error;

use super::{FontVariation, Presentation};

/// A fontconfig query failed.
#[derive(Debug, Error)]
pub enum DiscoveryError {
    /// Fontconfig could not load its configuration and font list.
    #[error("fontconfig could not load its configuration")]
    Configuration,
    /// A family or style name contains a NUL byte.
    #[error("font name {0:?} contains a NUL byte")]
    Name(String),
    /// Fontconfig could not allocate a query.
    #[error("fontconfig could not build a query")]
    Query,
    /// Fontconfig found no fonts at all.
    #[error("fontconfig found no fonts")]
    NoFonts,
}

/// What to ask fontconfig for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontDescriptor {
    /// Family name.
    pub family: Option<String>,
    /// Style name such as `Medium Italic`.
    pub style: Option<String>,
    /// A codepoint the font must cover.
    pub codepoint: Option<u32>,
    /// Size in points, rounded to a whole number for matching.
    pub size_points: Option<f32>,
    /// Prefer bold weight.
    pub bold: bool,
    /// Prefer italic slant.
    pub italic: bool,
    /// Variable font axes applied after loading.
    pub variations: Vec<FontVariation>,
}

/// A fontconfig configuration with the system and user font lists loaded.
pub struct FontDiscovery {
    config: NonNull<fontconfig_sys::FcConfig>,
}

impl Drop for FontDiscovery {
    fn drop(&mut self) {
        // SAFETY: the configuration came from FcInitLoadConfigAndFonts and is owned here.
        unsafe { fontconfig_sys::FcConfigDestroy(self.config.as_ptr()) };
    }
}

impl FontDiscovery {
    /// Loads the fontconfig configuration and font list.
    pub fn new() -> Result<Self, DiscoveryError> {
        // SAFETY: fontconfig initialization has no preconditions.
        let config = unsafe {
            fontconfig_sys::FcInit();
            fontconfig_sys::FcInitLoadConfigAndFonts()
        };
        NonNull::new(config)
            .map(|config| Self { config })
            .ok_or(DiscoveryError::Configuration)
    }

    /// Lists fonts from best to worst match for the descriptor.
    pub fn discover(
        &self,
        descriptor: &FontDescriptor,
    ) -> Result<DiscoveredFaces<'_>, DiscoveryError> {
        let pattern = OwnedPattern::from_descriptor(descriptor)?;
        // SAFETY: the pattern and configuration are live; fontconfig returns an owned set.
        let set = unsafe {
            fontconfig_sys::FcConfigSubstituteWithPat(
                self.config.as_ptr(),
                pattern.raw.as_ptr(),
                ptr::null_mut(),
                fontconfig_sys::FcMatchPattern,
            );
            fontconfig_sys::FcDefaultSubstitute(pattern.raw.as_ptr());
            let mut result = fontconfig_sys::FcResultMatch;
            let set = fontconfig_sys::FcFontSort(
                self.config.as_ptr(),
                pattern.raw.as_ptr(),
                0,
                ptr::null_mut(),
                &raw mut result,
            );
            if result != fontconfig_sys::FcResultMatch && !set.is_null() {
                fontconfig_sys::FcFontSetDestroy(set);
                return Err(DiscoveryError::NoFonts);
            }
            set
        };
        let set = NonNull::new(set).ok_or(DiscoveryError::NoFonts)?;
        Ok(DiscoveredFaces {
            discovery: self,
            pattern,
            set,
            next: 0,
            variations: descriptor.variations.clone(),
        })
    }

    /// The first family name of each monospace font, as `fc-list :spacing=mono family` lists
    /// them, sorted without repeats and cut to `families_max`.
    pub fn monospace_families(&self, families_max: usize) -> Result<Vec<String>, DiscoveryError> {
        // SAFETY: FcPatternCreate returns an owned pattern or null.
        let raw = NonNull::new(unsafe { fontconfig_sys::FcPatternCreate() })
            .ok_or(DiscoveryError::Query)?;
        let pattern = OwnedPattern { raw };
        pattern.add_integer(constants::FC_SPACING, constants::FC_MONO)?;
        // SAFETY: the object set is created, filled, read by FcFontList, and destroyed here; the
        // pattern and configuration are live; the listed set is owned and destroyed below.
        let set = unsafe {
            let objects = fontconfig_sys::FcObjectSetCreate();
            if objects.is_null() {
                return Err(DiscoveryError::Query);
            }
            let set = if fontconfig_sys::FcObjectSetAdd(objects, constants::FC_FAMILY.as_ptr()) == 0
            {
                ptr::null_mut()
            } else {
                fontconfig_sys::FcFontList(self.config.as_ptr(), pattern.raw.as_ptr(), objects)
            };
            fontconfig_sys::FcObjectSetDestroy(objects);
            set
        };
        let set = NonNull::new(set).ok_or(DiscoveryError::Query)?;
        // SAFETY: the set is live; `fonts` holds `nfont` patterns.
        let fonts = unsafe {
            let listed = set.as_ref();
            if listed.fonts.is_null() {
                &[]
            } else {
                std::slice::from_raw_parts(listed.fonts, usize::try_from(listed.nfont).unwrap_or(0))
            }
        };
        let mut families: Vec<String> = fonts
            .iter()
            .filter_map(|font| {
                let mut value: *mut fontconfig_sys::FcChar8 = ptr::null_mut();
                // SAFETY: the pattern belongs to the live set, which owns the string.
                let result = unsafe {
                    fontconfig_sys::FcPatternGetString(
                        *font,
                        constants::FC_FAMILY.as_ptr(),
                        0,
                        &raw mut value,
                    )
                };
                (result == fontconfig_sys::FcResultMatch && !value.is_null()).then(|| {
                    // SAFETY: fontconfig strings are NUL-terminated and live with the set.
                    unsafe { CStr::from_ptr(value.cast::<c_char>()) }
                        .to_string_lossy()
                        .into_owned()
                })
            })
            .filter(|family| !family.is_empty())
            .collect();
        // SAFETY: the set came from FcFontList and is owned here; no string from it remains.
        unsafe { fontconfig_sys::FcFontSetDestroy(set.as_ptr()) };
        families.sort();
        families.dedup();
        families.truncate(families_max);
        Ok(families)
    }
}

struct OwnedPattern {
    raw: NonNull<fontconfig_sys::FcPattern>,
}

impl Drop for OwnedPattern {
    fn drop(&mut self) {
        // SAFETY: the pattern is owned here.
        unsafe { fontconfig_sys::FcPatternDestroy(self.raw.as_ptr()) };
    }
}

impl OwnedPattern {
    fn from_descriptor(descriptor: &FontDescriptor) -> Result<Self, DiscoveryError> {
        // SAFETY: FcPatternCreate returns an owned pattern or null.
        let raw = NonNull::new(unsafe { fontconfig_sys::FcPatternCreate() })
            .ok_or(DiscoveryError::Query)?;
        let pattern = Self { raw };
        if let Some(family) = &descriptor.family {
            pattern.add_string(constants::FC_FAMILY, family)?;
        }
        if let Some(style) = &descriptor.style {
            pattern.add_string(constants::FC_STYLE, style)?;
        }
        if let Some(codepoint) = descriptor.codepoint {
            pattern.add_codepoint(codepoint)?;
        }
        if let Some(points) = descriptor.size_points.filter(|points| *points > 0.0) {
            #[allow(clippy::cast_possible_truncation)]
            let points = points.round() as c_int;
            pattern.add_integer(constants::FC_SIZE, points)?;
        }
        if descriptor.bold {
            pattern.add_integer(constants::FC_WEIGHT, constants::FC_WEIGHT_BOLD)?;
        }
        if descriptor.italic {
            pattern.add_integer(constants::FC_SLANT, constants::FC_SLANT_ITALIC)?;
        }
        pattern.add_integer(constants::FC_SPACING, constants::FC_MONO)?;
        Ok(pattern)
    }

    fn add_string(&self, object: &CStr, value: &str) -> Result<(), DiscoveryError> {
        let value = CString::new(value).map_err(|_| DiscoveryError::Name(value.to_owned()))?;
        // SAFETY: fontconfig copies the string into the live pattern.
        let added = unsafe {
            fontconfig_sys::FcPatternAddString(
                self.raw.as_ptr(),
                object.as_ptr(),
                value.as_ptr().cast(),
            )
        };
        if added == 0 {
            return Err(DiscoveryError::Query);
        }
        Ok(())
    }

    fn add_integer(&self, object: &CStr, value: c_int) -> Result<(), DiscoveryError> {
        // SAFETY: the pattern is live.
        let added = unsafe {
            fontconfig_sys::FcPatternAddInteger(self.raw.as_ptr(), object.as_ptr(), value)
        };
        if added == 0 {
            return Err(DiscoveryError::Query);
        }
        Ok(())
    }

    fn add_codepoint(&self, codepoint: u32) -> Result<(), DiscoveryError> {
        // SAFETY: the character set is created, copied into the pattern, and destroyed here.
        let added = unsafe {
            let charset = fontconfig_sys::FcCharSetCreate();
            if charset.is_null() {
                return Err(DiscoveryError::Query);
            }
            let added = fontconfig_sys::FcCharSetAddChar(charset, codepoint) != 0
                && fontconfig_sys::FcPatternAddCharSet(
                    self.raw.as_ptr(),
                    constants::FC_CHARSET.as_ptr(),
                    charset,
                ) != 0;
            fontconfig_sys::FcCharSetDestroy(charset);
            added
        };
        if added {
            Ok(())
        } else {
            Err(DiscoveryError::Query)
        }
    }
}

/// Fonts in match order, prepared one at a time.
pub struct DiscoveredFaces<'a> {
    discovery: &'a FontDiscovery,
    pattern: OwnedPattern,
    set: NonNull<fontconfig_sys::FcFontSet>,
    next: usize,
    variations: Vec<FontVariation>,
}

impl Drop for DiscoveredFaces<'_> {
    fn drop(&mut self) {
        // SAFETY: the set came from FcFontSort and is owned here.
        unsafe { fontconfig_sys::FcFontSetDestroy(self.set.as_ptr()) };
    }
}

impl Iterator for DiscoveredFaces<'_> {
    type Item = DiscoveredFace;

    fn next(&mut self) -> Option<DiscoveredFace> {
        // SAFETY: the set is live; `fonts` holds `nfont` patterns.
        let fonts = unsafe {
            let set = self.set.as_ref();
            if set.fonts.is_null() {
                return None;
            }
            std::slice::from_raw_parts(set.fonts, usize::try_from(set.nfont).unwrap_or(0))
        };
        while let Some(font) = fonts.get(self.next).copied() {
            self.next += 1;
            // SAFETY: both patterns are live; fontconfig returns an owned pattern or null.
            let prepared = unsafe {
                fontconfig_sys::FcFontRenderPrepare(
                    self.discovery.config.as_ptr(),
                    self.pattern.raw.as_ptr(),
                    font,
                )
            };
            if let Some(raw) = NonNull::new(prepared) {
                return Some(DiscoveredFace {
                    pattern: OwnedPattern { raw },
                    variations: self.variations.clone(),
                });
            }
        }
        None
    }
}

/// A discovered font that has not been opened yet.
pub struct DiscoveredFace {
    pattern: OwnedPattern,
    variations: Vec<FontVariation>,
}

impl DiscoveredFace {
    fn string(&self, object: &CStr) -> Option<&CStr> {
        self.string_at(object, 0)
    }

    fn string_at(&self, object: &CStr, position: c_int) -> Option<&CStr> {
        let mut value: *mut fontconfig_sys::FcChar8 = ptr::null_mut();
        // SAFETY: fontconfig points `value` at a string owned by the live pattern.
        let result = unsafe {
            fontconfig_sys::FcPatternGetString(
                self.pattern.raw.as_ptr(),
                object.as_ptr(),
                position,
                &raw mut value,
            )
        };
        if result != fontconfig_sys::FcResultMatch || value.is_null() {
            return None;
        }
        // SAFETY: fontconfig strings are NUL-terminated and live as long as the pattern.
        Some(unsafe { CStr::from_ptr(value.cast::<c_char>()) })
    }

    /// The font file.
    #[must_use]
    pub fn path(&self) -> Option<PathBuf> {
        self.string(constants::FC_FILE)
            .map(|path| PathBuf::from(OsStr::from_bytes(path.to_bytes())))
    }

    /// The face index within the file.
    #[must_use]
    pub fn index(&self) -> u32 {
        let mut index: c_int = 0;
        // SAFETY: the pattern is live.
        let result = unsafe {
            fontconfig_sys::FcPatternGetInteger(
                self.pattern.raw.as_ptr(),
                constants::FC_INDEX.as_ptr(),
                0,
                &raw mut index,
            )
        };
        if result == fontconfig_sys::FcResultMatch {
            // Fontconfig packs named-instance numbers into the upper 16 bits.
            u32::try_from(index).unwrap_or(0) & 0xFFFF
        } else {
            0
        }
    }

    /// The first family name.
    #[must_use]
    pub fn family(&self) -> String {
        self.string(constants::FC_FAMILY)
            .map(|family| family.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Whether any of the face's family names equals `family`, ignoring ASCII case.
    #[must_use]
    pub fn has_family(&self, family: &str) -> bool {
        (0..)
            .map_while(|position| self.string_at(constants::FC_FAMILY, position))
            .any(|name| name.to_string_lossy().eq_ignore_ascii_case(family))
    }

    /// The full face name, such as `DejaVu Sans Mono Bold`.
    #[must_use]
    pub fn full_name(&self) -> String {
        self.string(constants::FC_FULLNAME)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub(crate) fn variations(&self) -> &[FontVariation] {
        &self.variations
    }

    /// Whether the font covers `codepoint`, and when `presentation` is given, whether
    /// fontconfig tags it as an emoji font (`und-zsye`) for emoji presentation.
    #[must_use]
    pub fn has_codepoint(&self, codepoint: u32, presentation: Option<Presentation>) -> bool {
        let raw = self.pattern.raw.as_ptr();
        let mut charset = ptr::null_mut();
        // SAFETY: the character set belongs to the live pattern.
        let covered = unsafe {
            fontconfig_sys::FcPatternGetCharSet(
                raw,
                constants::FC_CHARSET.as_ptr(),
                0,
                &raw mut charset,
            ) == fontconfig_sys::FcResultMatch
                && !charset.is_null()
                && fontconfig_sys::FcCharSetHasChar(charset, codepoint) != 0
        };
        if !covered {
            return false;
        }
        let Some(desired) = presentation else {
            return true;
        };
        let mut langset = ptr::null_mut();
        // SAFETY: the language set belongs to the live pattern.
        let emoji = unsafe {
            fontconfig_sys::FcPatternGetLangSet(
                raw,
                constants::FC_LANG.as_ptr(),
                0,
                &raw mut langset,
            ) == fontconfig_sys::FcResultMatch
                && !langset.is_null()
                && fontconfig_sys::FcLangSetHasLang(langset, c"und-zsye".as_ptr().cast())
                    == fontconfig_sys::FcLangEqual
        };
        let actual = if emoji {
            Presentation::Emoji
        } else {
            Presentation::Text
        };
        actual == desired
    }
}
