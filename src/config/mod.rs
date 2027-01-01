mod deserialize;
#[cfg(feature = "schema")]
mod json_schema;
pub mod runtime;
mod schema;
#[cfg(test)]
mod tests;
pub mod validate;

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::{env, fs};

use anyhow::{Context, anyhow};
use directories::ProjectDirs;
pub use schema::*;
use tracing::info;

use crate::utils::atomic_file;

// The repository uses a local schema. Installed configs follow the matching release.
pub const SCHEMA_FILE: &str = cfg_select! {
    core_manage => "config.schema.json",
    _ => "config.android.schema.json",
};

const SCHEMA_URL: &str = const_format::concatcp!(
    env!("CARGO_PKG_REPOSITORY"),
    "/releases/download/v",
    env!("CARGO_PKG_VERSION"),
    "/",
    SCHEMA_FILE
);

static DEFAULT_CONFIG: &str = const_format::str_replace!(
    include_str!("../../.config/config.yaml"),
    "./config.schema.json",
    SCHEMA_URL
);
pub static PROJECT_NAME: LazyLock<&'static str> = LazyLock::new(|| {
    let s = env!("CARGO_CRATE_NAME").replace('-', "_").to_ascii_uppercase();
    Box::leak(s.into_boxed_str())
});

#[derive(Debug)]
pub struct LoadedConfig {
    pub config: Config,
    pub config_path: PathBuf,
    pub runtime_path: PathBuf,
}

impl Deref for LoadedConfig {
    type Target = Config;

    fn deref(&self) -> &Self::Target {
        &self.config
    }
}

impl LoadedConfig {
    pub fn try_apply_runtime(&mut self) {
        if !self.config.runtime_config {
            return;
        }
        runtime::try_load_and_apply(&mut self.config, &self.runtime_path);
    }
}

pub fn load(path: Option<PathBuf>) -> anyhow::Result<LoadedConfig> {
    let explicit_config = path.is_some();
    // Relative paths in the configuration resolve against the config file's directory, so
    // that directory must be absolute; `core start` passes them to processes that run in
    // other directories.
    let config_path = std::path::absolute(path.unwrap_or_else(get_config_path))?;
    let runtime_path = runtime::runtime_path_for(&config_path);
    info!("Using config file at `{}`", config_path.display());
    info!("Using runtime config file at `{}`", runtime_path.display());

    let mut config = if config_path.is_file() {
        read_from_file(&config_path)?
    } else {
        if explicit_config {
            return Err(anyhow!("Config file `{}` does not exist", config_path.display()));
        }

        // If default config file does not exist, create one with default content.
        let default_config = default_config()?;
        let directory = config_path.parent().context("Default config has no parent directory")?;
        fs::create_dir_all(directory)
            .with_context(|| format!("Fail to create directory `{}`", directory.display()))?;
        atomic_file::write(&config_path, DEFAULT_CONFIG.as_bytes())
            .with_context(|| format!("Fail to write file `{}`", config_path.display()))?;
        info!("Created default config file at `{}`", config_path.display());
        default_config
    };

    if let Some(parent) = config_path.parent() {
        config.mihomo.resolve_relative_to(parent);
        #[cfg(core_manage)]
        if let Some(manage) = &mut config.manage {
            manage.resolve_relative_to(parent)?;
        }
    }

    Ok(LoadedConfig { config, config_path, runtime_path })
}

pub fn default_config() -> anyhow::Result<Config> {
    let default_config: Config = yaml_serde::from_str(DEFAULT_CONFIG)?;
    default_config.validate()?;
    Ok(default_config)
}

fn read_from_file(path: &Path) -> anyhow::Result<Config> {
    if !path.is_file() {
        return Err(anyhow!("Config file `{}` does not exist", path.display()));
    }
    let result =
        fs::File::open(path).with_context(|| format!("Fail to open file `{}`", path.display()))?;
    let cfg: Config = yaml_serde::from_reader(result)
        .with_context(|| format!("Fail to deserialize file `{}`", path.display()))?;
    cfg.validate().with_context(|| format!("Invalid config file `{}`", path.display()))?;
    Ok(cfg)
}

pub fn get_config_path() -> PathBuf {
    cfg_select! {
        test => {
            use std::cell::RefCell;
            thread_local! {
                static TEST_CONFIG_PATH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
            }
            TEST_CONFIG_PATH.with(|cell| {
                let mut opt = cell.borrow_mut();
                if opt.is_none() {
                    *opt = Some(temp_config_path());
                }
                opt.as_ref().unwrap().clone()
            })
        }
        _ => get_project_dir().config_dir().join("config.yaml"),
    }
}

#[cfg(test)]
pub fn temp_config_path() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static TEST_CONFIG_SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = TEST_CONFIG_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut path = env::temp_dir();
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    path.push(format!(".test_{}_{nanos}_{sequence}.yaml", env!("CARGO_PKG_NAME")));
    path
}

#[allow(dead_code)]
pub fn get_project_dir() -> ProjectDirs {
    ProjectDirs::from("io.github", "potoo0", env!("CARGO_PKG_NAME"))
        .ok_or(anyhow!("Fail to determine project directory"))
        .unwrap()
}
