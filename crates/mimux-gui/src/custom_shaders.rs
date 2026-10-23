//! The configured `custom-shader` files, translated for the renderer with the loading rules of
//! Ghostty 1.3.1's `shadertoy.loadFromFiles`: shaders keep their configured order, a missing
//! optional (`?`-prefixed) file is skipped, and any other failure leaves no shader running, so
//! the terminal draws as it does without them.
//!
//! The caller supplies the file reader, so the window reads the configured files and the
//! screenshot oracle its fixtures. Translating compiles with glslang, so the window loads its
//! shaders off the GTK thread.

use std::{
    fs::File,
    io::{self, Read as _},
    path::{Path, PathBuf},
};

use mimux_models::ghostty::config;
use mimux_terminal_renderer::shadertoy::{self, CustomShaderError};

/// Ghostty reads at most this much of a shader file.
pub const SHADER_FILE_BYTES_MAX: u64 = 4 * 1024 * 1024;

/// What loading the configured shaders produced.
#[derive(Debug, Default)]
pub struct CustomShaderLoad {
    /// The translated shaders in configured order; empty when any of them failed.
    pub shaders: Vec<shadertoy::CustomShader>,
    /// The files that translated, in configured order.
    pub translated: Vec<PathBuf>,
    /// Every shader that failed.
    pub problems: Vec<CustomShaderProblem>,
}

/// A configured shader that could not run.
#[derive(Debug, thiserror::Error)]
#[error("custom shader `{}`: {error}", path.display())]
pub struct CustomShaderProblem {
    pub path: PathBuf,
    pub error: CustomShaderLoadError,
}

#[derive(Debug, thiserror::Error)]
pub enum CustomShaderLoadError {
    #[error("reading the file failed: {0}")]
    Read(#[from] io::Error),
    #[error(transparent)]
    Translate(#[from] CustomShaderError),
}

/// Reads and translates `configured` through `read`, reporting every failure.
pub fn load_custom_shaders(
    configured: &[config::CustomShader],
    mut read: impl FnMut(&Path) -> io::Result<Vec<u8>>,
) -> CustomShaderLoad {
    let mut load = CustomShaderLoad::default();
    let mut shaders = Vec::with_capacity(configured.len());
    for shader in configured {
        let path = shader.path.as_ref();
        let translated = match read(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound && shader.optional => continue,
            Err(error) => Err(CustomShaderLoadError::Read(error)),
            Ok(source) => shadertoy::CustomShader::from_source(&source).map_err(Into::into),
        };
        match translated {
            Ok(translated) => {
                shaders.push(translated);
                load.translated.push(path.to_owned());
            }
            Err(error) => load.problems.push(CustomShaderProblem {
                path: path.to_owned(),
                error,
            }),
        }
    }
    if load.problems.is_empty() {
        load.shaders = shaders;
    }
    load
}

/// Reads a shader file of at most [`SHADER_FILE_BYTES_MAX`] bytes.
pub fn read_shader_file(path: &Path) -> io::Result<Vec<u8>> {
    let mut source = Vec::new();
    File::open(path)?
        .take(SHADER_FILE_BYTES_MAX + 1)
        .read_to_end(&mut source)?;
    if u64::try_from(source.len()).unwrap_or(u64::MAX) > SHADER_FILE_BYTES_MAX {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!("the file is larger than {SHADER_FILE_BYTES_MAX} bytes"),
        ));
    }
    Ok(source)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use mimux_models::ghostty::ShaderPath;

    use super::*;

    const TINTED: &str = "void mainImage(out vec4 fragColor, in vec2 fragCoord) {\n\
        fragColor = texture(iChannel0, fragCoord / iResolution.xy) * vec4(1.0, 0.5, 0.5, 1.0);\n\
    }\n";

    fn configured(path: &str, optional: bool) -> config::CustomShader {
        config::CustomShader {
            path: ShaderPath::try_new(PathBuf::from(path)).unwrap(),
            optional,
        }
    }

    fn files(entries: &[(&str, &str)]) -> impl FnMut(&Path) -> io::Result<Vec<u8>> {
        let files: HashMap<PathBuf, Vec<u8>> = entries
            .iter()
            .map(|(path, source)| (PathBuf::from(path), source.as_bytes().to_vec()))
            .collect();
        move |path| {
            files
                .get(path)
                .cloned()
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
        }
    }

    #[test]
    fn shaders_load_in_order_and_missing_optional_ones_are_skipped() {
        let load = load_custom_shaders(
            &[
                configured("/shaders/a.glsl", false),
                configured("/shaders/absent.glsl", true),
                configured("/shaders/b.glsl", false),
            ],
            files(&[("/shaders/a.glsl", TINTED), ("/shaders/b.glsl", TINTED)]),
        );
        assert!(load.problems.is_empty(), "{:?}", load.problems);
        assert_eq!(load.shaders.len(), 2);
        assert_eq!(
            load.translated,
            [
                PathBuf::from("/shaders/a.glsl"),
                PathBuf::from("/shaders/b.glsl")
            ]
        );
    }

    #[test]
    fn one_failing_shader_leaves_none_running_and_every_failure_is_reported() {
        let load = load_custom_shaders(
            &[
                configured("/shaders/a.glsl", false),
                configured("/shaders/missing.glsl", false),
                configured("/shaders/broken.glsl", false),
            ],
            files(&[
                ("/shaders/a.glsl", TINTED),
                (
                    "/shaders/broken.glsl",
                    "void mainImage(out vec4 c, in vec2 p) { c = 1; }",
                ),
            ]),
        );
        assert_eq!(load.shaders.len(), 0);
        let failed: Vec<_> = load
            .problems
            .iter()
            .map(|problem| {
                (
                    problem.path.to_str().unwrap(),
                    matches!(problem.error, CustomShaderLoadError::Read(_)),
                )
            })
            .collect();
        assert_eq!(
            failed,
            [
                ("/shaders/missing.glsl", true),
                ("/shaders/broken.glsl", false)
            ]
        );
    }

    #[test]
    fn oversized_shader_files_are_unreadable() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("huge.glsl");
        let limit = usize::try_from(SHADER_FILE_BYTES_MAX).unwrap();
        std::fs::write(&path, "/".repeat(limit + 1)).unwrap();
        assert_eq!(
            read_shader_file(&path).unwrap_err().kind(),
            io::ErrorKind::FileTooLarge
        );
        std::fs::write(&path, TINTED).unwrap();
        assert_eq!(read_shader_file(&path).unwrap(), TINTED.as_bytes());
    }
}
