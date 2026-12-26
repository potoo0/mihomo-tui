use std::process::ExitCode;

use mihomo_tui::{cli, panic};

#[tokio::main]
async fn main() -> anyhow::Result<ExitCode> {
    panic::init()?;
    cli::run().await
}
