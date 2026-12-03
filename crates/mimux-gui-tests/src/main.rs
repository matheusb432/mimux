//! The production server, built in this package so its integration tests can start it by path.

fn main() -> anyhow::Result<()> {
    mimux_server::run(mimux_server::embedded_client!(
        "../mimux-server/browser-dist"
    ))
}
