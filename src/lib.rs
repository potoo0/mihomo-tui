mod api;
mod app;
pub mod cli;
mod components;
mod config;
mod i18n;
mod logging;
#[cfg(core_manage)]
mod mihomo;
mod models;
pub mod panic;
mod store;
mod ui;
mod utils;
mod version_update;

rust_i18n::i18n!("locales", fallback = "en");

#[cfg(feature = "schema")]
pub use config::{Config, SCHEMA_FILE};
