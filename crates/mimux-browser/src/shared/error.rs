use std::{error::Error, fmt::Debug};

pub(crate) fn opaque_diagnostic(error: &impl Debug) -> anyhow::Error {
    anyhow::anyhow!("{error:?}")
}

pub(crate) fn log_error(context: impl Into<String>, error: impl Error + Send + Sync + 'static) {
    let report = anyhow::Error::new(error).context(context.into());
    let message = format!("{report:#}");

    #[cfg(target_arch = "wasm32")]
    web_sys::console::error_1(&message.into());
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{message}");
}

pub(crate) fn log_warning(context: impl Into<String>, error: impl Error + Send + Sync + 'static) {
    let report = anyhow::Error::new(error).context(context.into());
    let message = format!("{report:#}");

    #[cfg(target_arch = "wasm32")]
    web_sys::console::warn_1(&message.into());
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{message}");
}
