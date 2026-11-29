use std::{error::Error, fmt::Debug};

pub(crate) fn opaque_diagnostic(error: &impl Debug) -> anyhow::Error {
    anyhow::anyhow!("{error:?}")
}

fn error_report_message(
    context: impl Into<String>,
    error: impl Error + Send + Sync + 'static,
) -> String {
    let report = anyhow::Error::new(error).context(context.into());
    format!("{report:#}")
}

pub(crate) fn log_error(context: impl Into<String>, error: impl Error + Send + Sync + 'static) {
    let message = error_report_message(context, error);
    crate::shared::client_events::record_error(&message);

    #[cfg(target_arch = "wasm32")]
    web_sys::console::error_1(&message.into());
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{message}");
}

pub(crate) fn log_warning(context: impl Into<String>, error: impl Error + Send + Sync + 'static) {
    let message = error_report_message(context, error);

    #[cfg(target_arch = "wasm32")]
    web_sys::console::warn_1(&message.into());
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{message}");
}
