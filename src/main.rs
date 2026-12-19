use std::process::ExitCode;

mod api;
mod app;
mod cli;
mod components;
mod config;
mod i18n;
mod logging;
mod mihomo;
mod models;
mod panic;
mod store;
mod ui;
mod utils;
mod version_update;

rust_i18n::i18n!("locales", fallback = "en");

#[tokio::main]
async fn main() -> anyhow::Result<ExitCode> {
    panic::init()?;
    cli::run().await
}
