use std::path::Path;

use anyhow::{Context, Result, anyhow};
use grass::{Options, OutputStyle};
use lightningcss::{
    stylesheet::{MinifyOptions, ParserFlags, ParserOptions, PrinterOptions, StyleSheet},
    targets::{Browsers, Features, Targets},
};

fn optimize_release(stylesheet: &str, input: &Path) -> Result<String> {
    let targets = Targets {
        browsers: Some(Browsers {
            safari: Some((16 << 16) | (4 << 8)),
            ios_saf: Some((16 << 16) | (4 << 8)),
            firefox: Some(128 << 16),
            chrome: Some(111 << 16),
            ..Browsers::default()
        }),
        include: Features::Nesting | Features::MediaQueries,
        exclude: Features::LogicalProperties | Features::DirSelector | Features::LightDark,
    };
    let mut output = stylesheet.to_owned();
    // A second pass merges rules exposed when nesting is lowered.
    for _ in 0..2 {
        output = {
            let mut parsed = StyleSheet::parse(
                &output,
                ParserOptions {
                    filename: input.display().to_string(),
                    flags: ParserFlags::CUSTOM_MEDIA | ParserFlags::DEEP_SELECTOR_COMBINATOR,
                    ..ParserOptions::default()
                },
            )
            .map_err(|error| anyhow!("{error}"))?;
            parsed
                .minify(MinifyOptions {
                    targets,
                    ..MinifyOptions::default()
                })
                .map_err(|error| anyhow!("{error}"))?;
            parsed
                .to_css(PrinterOptions {
                    minify: true,
                    targets,
                    ..PrinterOptions::default()
                })
                .map_err(|error| anyhow!("{error}"))?
                .code
        };
    }
    Ok(output.replace("@media not (", "@media not all and ("))
}

pub fn exec(root: &Path) -> Result<()> {
    let input = root.join("crates/mimux-browser/src/app/styles/app.scss");
    let stylesheet = grass::from_path(&input, &Options::default().style(OutputStyle::Expanded))
        .with_context(|| format!("compiling {}", input.display()))?;
    let stylesheet = if std::env::var("TRUNK_PROFILE").ok().as_deref() == Some("release") {
        optimize_release(&stylesheet, &input)
            .with_context(|| format!("optimizing {}", input.display()))?
    } else {
        stylesheet
    };
    let output_directory = root.join("target/css/mimux");
    std::fs::create_dir_all(&output_directory)
        .with_context(|| format!("creating {}", output_directory.display()))?;
    let output = output_directory.join("generated.css");
    let unchanged = match std::fs::read(&output) {
        Ok(previous) => previous == stylesheet.as_bytes(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            return Err(error).with_context(|| format!("reading {}", output.display()));
        }
    };
    if !unchanged {
        std::fs::write(&output, stylesheet)
            .with_context(|| format!("writing {}", output.display()))?;
    }
    println!("Compiled {} -> {}", input.display(), output.display());
    Ok(())
}
