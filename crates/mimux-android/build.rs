use slint_build::{CompilerConfiguration, DefaultTranslationContext};

fn main() {
    // The testing backend finds elements through the compiler's debug info, which the Android
    // library leaves out.
    let target_is_android = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "android");
    let configuration = CompilerConfiguration::new()
        .with_style("material-dark".to_owned())
        .with_bundled_translations("lang")
        .with_default_translation_context(DefaultTranslationContext::None)
        .with_debug_info(!target_is_android);
    if let Err(error) = slint_build::compile_with_config("ui/app.slint", configuration) {
        eprintln!("ui/app.slint does not compile: {error}");
        std::process::exit(1);
    }
}
