use std::io::Write as _;

#[path = "../../../cli_version.rs"]
mod cli_version;

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    if std::env::args_os().skip(1).eq(["--version"]) {
        writeln!(
            std::io::stdout().lock(),
            "pwf-mcp {}",
            *cli_version::VERSION
        )?;
        return Ok(());
    }
    pwf_mcp::run().await
}
