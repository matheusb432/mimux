use std::{error::Error, path::PathBuf};

use leptos_i18n_build::{Config, ParseOptions, TranslationsInfos, options::CodegenOptions};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=Cargo.toml");

    let output_dir = PathBuf::from(
        std::env::var_os("OUT_DIR").ok_or_else(|| std::io::Error::other("OUT_DIR is not set"))?,
    );
    let output = output_dir.join("i18n");
    let config = Config::new("en")?
        .add_locale("pt-BR")?
        .parse_options(ParseOptions::new().interpolate_display(true));
    let translations = TranslationsInfos::parse(config)?;

    translations.emit_diagnostics();
    translations.rerun_if_locales_changed();
    // Locale string arrays are promoted constants.
    let attributes = r"#![allow(
        clippy::default_trait_access,
        clippy::excessive_nesting,
        clippy::expect_used,
        clippy::ignored_unit_patterns,
        clippy::large_stack_arrays,
        clippy::match_same_arms,
        clippy::must_use_candidate,
        clippy::single_match_else,
        clippy::too_many_lines,
        clippy::used_underscore_binding
    )]"
    .parse()?;
    let codegen = CodegenOptions::new().top_level_attributes(Some(attributes));
    translations.generate_i18n_module_with_options(output, codegen)?;
    Ok(())
}
