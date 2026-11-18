//! The shader strip scene of `mimux-gui dev-agents`: the Appearance panel beside the glass scenes'
//! terminal with its strip open on invented landscapes, the one after the kept one highlighted,
//! their pictures drawn by the window's shader workshop from invented shader files and an invented
//! catalog in a directory of the scene's own.

use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
};

use anyhow::Context as _;
use mimux_gui::appearance_choices::ShaderFiles;
use mimux_models::ghostty::{ShaderPath, config::CustomShader};

use super::LANDSCAPE_SHADER;
use crate::{
    appearance_panel_widget::ShaderStrip,
    glass_look,
    shader_pictures::ShaderPictures,
    shader_workshop::ShaderWorkshop,
    stage_card_glass::{CardBackdrop, StageCardGlass},
    terminal_config::ConfigSource,
    terminal_surface::TerminalSurface,
};

/// The invented landscapes: a tint over the glass scenes' landscape each, by name.
const LANDSCAPES: [(&str, &str, [f32; 3]); 5] = [
    (
        "aurora_ridge",
        "Night ridges under a slow green aurora",
        [1.0, 1.0, 1.0],
    ),
    (
        "copper_dunes",
        "Warm dunes in a copper dusk",
        [1.3, 0.85, 0.55],
    ),
    (
        "moss_hollow",
        "A damp green hollow at first light",
        [0.7, 1.15, 0.7],
    ),
    (
        "tidal_glow",
        "Teal water glowing under a low moon",
        [0.55, 1.05, 1.2],
    ),
    ("violet_mesa", "Mesas in violet haze", [1.05, 0.7, 1.3]),
];
/// The invented shaders of the other roles: name, role, description, and source.
const OTHERS: [(&str, &str, &str, &str); 5] = [
    (
        "cursor_ember_pack",
        "cursor",
        "A warm glow breathing around the cursor",
        CURSOR_GLOW,
    ),
    (
        "cursor_comet_trail",
        "trail",
        "A fading streak along each jump",
        TRAIL,
    ),
    (
        "spark_burst",
        "typing",
        "Small sparks at the cursor as it moves",
        TYPING,
    ),
    (
        "scan_lines",
        "overlay",
        "Faint moving scan lines over everything",
        OVERLAY,
    ),
    ("soft_vignette", "overlay", "Darkened corners", VIGNETTE),
];
const CURSOR_GLOW: &str = "\
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    fragColor = texture(iChannel0, fragCoord / iResolution.xy);
    vec2 center = iCurrentCursor.xy + vec2(iCurrentCursor.z, -iCurrentCursor.w) * 0.5;
    float glow = exp(-length(fragCoord - center) / (iCurrentCursor.w * (1.2 + 0.3 * sin(iTime * 3.0))));
    fragColor.rgb += vec3(1.0, 0.55, 0.2) * glow * 0.8;
}
";
const TRAIL: &str = "\
float segment(vec2 point, vec2 from, vec2 to) {
    vec2 along = to - from;
    float reach = clamp(dot(point - from, along) / max(dot(along, along), 1.0), 0.0, 1.0);
    return length(point - from - along * reach);
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    fragColor = texture(iChannel0, fragCoord / iResolution.xy);
    vec2 current = iCurrentCursor.xy + vec2(iCurrentCursor.z, -iCurrentCursor.w) * 0.5;
    vec2 previous = iPreviousCursor.xy + vec2(iPreviousCursor.z, -iPreviousCursor.w) * 0.5;
    float age = clamp((iTime - iTimeCursorChange) / 0.4, 0.0, 1.0);
    float away = segment(fragCoord, mix(previous, current, age), current);
    float glow = smoothstep(iCurrentCursor.w * 0.6, 0.0, away) * (1.0 - age);
    fragColor.rgb = mix(fragColor.rgb, vec3(0.55, 0.8, 1.0), glow);
}
";
const TYPING: &str = "\
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    fragColor = texture(iChannel0, fragCoord / iResolution.xy);
    vec2 center = iCurrentCursor.xy + vec2(iCurrentCursor.z, -iCurrentCursor.w) * 0.5;
    float age = clamp((iTime - iTimeCursorChange) / 0.5, 0.0, 1.0);
    vec2 offset = fragCoord - center;
    float ring = abs(length(offset) - age * iCurrentCursor.w * 2.0);
    float sparks = step(0.6, fract(atan(offset.y, offset.x) * 1.9));
    fragColor.rgb += vec3(1.0, 0.85, 0.4) * smoothstep(3.0, 0.0, ring) * sparks * (1.0 - age);
}
";
const OVERLAY: &str = "\
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec4 terminal = texture(iChannel0, fragCoord / iResolution.xy);
    float scan = 0.92 + 0.08 * sin(fragCoord.y * 3.14159 + iTime * 4.0);
    fragColor = vec4(terminal.rgb * scan, terminal.a);
}
";
const VIGNETTE: &str = "\
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec4 terminal = texture(iChannel0, uv);
    fragColor = vec4(terminal.rgb * (1.0 - 0.45 * length(uv - 0.5)), terminal.a);
}
";

/// The scene's invented shaders, catalog, and Mimux configuration, and the strip and pictures the
/// panel shows them with.
pub(super) struct ShaderScene {
    directory: tempfile::TempDir,
    pub(super) strip: Rc<ShaderStrip>,
    pub(super) pictures: Rc<ShaderPictures>,
}

impl ShaderScene {
    /// Writes the invented shaders and opens the strip, closed, over `stage`, the terminal
    /// `surface` blurring beneath it.
    pub(super) fn new(
        stage: &gtk4::Overlay,
        surface: &Rc<TerminalSurface<()>>,
    ) -> anyhow::Result<Self> {
        let directory = tempfile::tempdir().context("making the scene's shader directory")?;
        let shaders = directory.path().join("shaders");
        std::fs::create_dir_all(&shaders).context("making the scene's shader directory")?;
        let mut catalog = String::new();
        for (name, description, [red, green, blue]) in LANDSCAPES {
            let source = format!(
                "#define mainImage invented_landscape\n{LANDSCAPE_SHADER}\n#undef mainImage\n\
                 void mainImage(out vec4 fragColor, in vec2 fragCoord) {{\n\
                 invented_landscape(fragColor, fragCoord);\n\
                 fragColor.rgb *= vec3({red:.2}, {green:.2}, {blue:.2});\n}}\n"
            );
            std::fs::write(shaders.join(format!("{name}.glsl")), source)
                .context("writing an invented landscape")?;
            let _ = write!(
                catalog,
                "[[shaders]]\nname = \"{name}\"\nrole = \"landscape\"\ndescription = \"{description}\"\n\n"
            );
        }
        for (name, role, description, source) in OTHERS {
            std::fs::write(shaders.join(format!("{name}.glsl")), source)
                .context("writing an invented shader")?;
            let _ = write!(
                catalog,
                "[[shaders]]\nname = \"{name}\"\nrole = \"{role}\"\ndescription = \"{description}\"\n\n"
            );
        }
        std::fs::write(directory.path().join("catalog.toml"), catalog)
            .context("writing the invented catalog")?;
        std::fs::write(
            directory.path().join("config.toml"),
            "[ghostty]\nshader_catalog = \"catalog.toml\"\n",
        )
        .context("writing the scene's Mimux configuration")?;
        let pictures_config = directory.path().join("pictures.ghostty");
        std::fs::write(
            &pictures_config,
            "font-size = 11\nbackground = 14101c\nforeground = ddd8e4\n",
        )
        .context("writing the pictures' configuration")?;
        let strip = ShaderStrip::new();
        stage.add_overlay(strip.widget());
        strip
            .glass()
            .follow_backdrop(stage, glass_follower(surface));
        let workshop = Rc::new(ShaderWorkshop::new(&ConfigSource::File(pictures_config)));
        let pictures = ShaderPictures::new(workshop);
        Ok(Self {
            directory,
            strip,
            pictures,
        })
    }

    /// Mimux's configuration, which names the invented catalog.
    pub(super) fn configuration(&self) -> PathBuf {
        self.directory.path().join("config.toml")
    }

    pub(super) fn shader_files(&self) -> ShaderFiles {
        ShaderFiles::Directory(self.directory.path().join("shaders"))
    }

    /// What the invented Ghostty configuration runs: the first landscape.
    pub(super) fn inherited_shaders(&self) -> anyhow::Result<Vec<CustomShader>> {
        let path = shader_path(self.directory.path(), LANDSCAPES[0].0)?;
        Ok(vec![CustomShader {
            path,
            optional: false,
        }])
    }
}

fn shader_path(directory: &Path, name: &str) -> anyhow::Result<ShaderPath> {
    Ok(ShaderPath::try_new(
        directory.join("shaders").join(format!("{name}.glsl")),
    )?)
}

/// Blurs the terminal beneath the strip while the terminal alone lies beneath it.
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
