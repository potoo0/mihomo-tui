use std::path::PathBuf;

use serde::Deserialize;

use super::MihomoPaths;

cfg_select! {
    target_os = "linux" => {
        mod linux;
        pub(super) use linux::Direct;
        pub use linux::State as DirectState;
    }
    _ => {
        mod unsupported;
        pub(super) use unsupported::Direct;
    }
}

/// A Mihomo installation run directly by the current user.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct DirectConfig {
    #[serde(flatten)]
    pub paths: MihomoPaths,
    /// Archived `mihomo.log` files to keep; 0 keeps only the current log.
    #[serde(default = "default_log_max_archives")]
    pub log_max_archives: usize,
}

const fn default_log_max_archives() -> usize {
    8
}

/// Direct's runtime and persistent files. Only the Linux backend uses the individual files.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Clone)]
pub struct DirectPaths {
    pub runtime_dir: PathBuf,
    pub data_dir: PathBuf,
    pub lock: PathBuf,
    pub record: PathBuf,
    pub trust: PathBuf,
    pub log: PathBuf,
}

#[cfg(any(target_os = "linux", test))]
impl DirectPaths {
    pub fn new(runtime_dir: PathBuf, data_dir: PathBuf) -> Self {
        Self {
            lock: runtime_dir.join("lock"),
            record: runtime_dir.join("process.json"),
            trust: data_dir.join("trusted.json"),
            log: data_dir.join("mihomo.log"),
            runtime_dir,
            data_dir,
        }
    }
}
