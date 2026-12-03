fn main() -> anyhow::Result<()> {
    mimux_server::run(mimux_server::embedded_client!("browser-dist"))
}
