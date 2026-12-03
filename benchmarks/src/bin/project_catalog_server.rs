//! The production server with `SQLx` statement logging for catalog measurements.

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter("sqlx::query=debug")
        .json()
        .without_time()
        .init();
    mimux_server::run(mimux_server::embedded_client!(
        "../crates/mimux-server/browser-dist"
    ))
}
