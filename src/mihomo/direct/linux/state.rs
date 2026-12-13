use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use rustix::process::geteuid;
use serde::{Deserialize, Serialize};

use crate::config::get_project_dir;
use crate::mihomo::DirectPaths;
use crate::mihomo::process::ProcessRecord;
use crate::utils::atomic_file;

/// Holds the exclusive Direct lock until the state is dropped.
pub struct State {
    _lock: File,
    pub paths: DirectPaths,
}

impl Default for DirectPaths {
    fn default() -> Self {
        let dirs = get_project_dir();
        let runtime = dirs.runtime_dir().unwrap_or(dirs.cache_dir()).join("direct");
        let data = dirs.data_local_dir().join("direct");
        Self::new(runtime, data)
    }
}

impl DirectPaths {
    pub fn for_current_user() -> Option<Self> {
        Some(Self::default())
    }
}

impl State {
    pub fn open(paths: DirectPaths) -> Result<Self> {
        prepare_dir(&paths.runtime_dir)?;
        prepare_dir(&paths.data_dir)?;
        let lock = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .open(&paths.lock)?;
        lock.lock().context("Lock Direct Mihomo state")?;
        Ok(Self { _lock: lock, paths })
    }

    /// Loads the saved process record, or returns `None` if it does not exist.
    pub fn load_record(&self) -> Result<Option<RunningCore>> {
        match fs::read(&self.paths.record) {
            Ok(bytes) => {
                Ok(Some(serde_json::from_slice(&bytes).context("Invalid Direct process record")?))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).context("Read Direct process record"),
        }
    }

    pub fn save_record(&self, core: &RunningCore) -> Result<()> {
        atomic_file::write(&self.paths.record, &serde_json::to_vec(core)?)
    }

    /// Keep the record if stopping fails so a later attempt can find the process.
    pub fn stop_managed(&self, process: &ProcessRecord) -> Result<()> {
        process.stop()?;
        self.clear_record()
    }

    pub fn clear_record(&self) -> Result<()> {
        fs::remove_file(&self.paths.record).context("Clear Direct process record")
    }
}

/// Creates `path` as a directory private to the current user, or verifies an existing one
/// already is.
fn prepare_dir(path: &Path) -> Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .with_context(|| format!("Create Direct state directory {path:?}"))?;
    let metadata = fs::symlink_metadata(path)?;
    let uid = geteuid().as_raw();
    ensure!(
        metadata.is_dir() && metadata.uid() == uid && metadata.mode() & 0o077 == 0,
        "Direct state directory {path:?} must be private to the current user"
    );
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub struct RunningCore {
    pub process: ProcessRecord,
    pub config_path: PathBuf,
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use tempfile::TempDir;

    use super::*;

    #[test]
    fn paths_resolve_files_without_creating_directories() -> Result<()> {
        let dir = TempDir::new()?;
        let paths = DirectPaths::new(dir.path().join("run"), dir.path().join("data"));
        assert_eq!(paths.lock, dir.path().join("run/lock"));
        assert_eq!(paths.record, dir.path().join("run/process.json"));
        assert_eq!(paths.trust, dir.path().join("data/trusted.json"));
        assert_eq!(paths.log, dir.path().join("data/mihomo.log"));
        assert!(!paths.runtime_dir.exists());
        assert!(!paths.data_dir.exists());
        Ok(())
    }

    #[test]
    fn state_holds_the_lock_until_dropped() -> Result<()> {
        let directory = TempDir::new()?;
        let paths =
            DirectPaths::new(directory.path().join("runtime"), directory.path().join("data"));
        let state = State::open(paths)?;
        let other = OpenOptions::new().write(true).open(&state.paths.lock)?;
        assert!(matches!(other.try_lock(), Err(fs::TryLockError::WouldBlock)));
        drop(state);
        other.try_lock()?;
        Ok(())
    }

    #[test]
    fn prepare_dir_keeps_the_state_directory_private() -> Result<()> {
        let directory = TempDir::new()?;
        let state = directory.path().join("direct");
        prepare_dir(&state)?;
        assert_eq!(fs::symlink_metadata(&state)?.permissions().mode() & 0o777, 0o700);
        prepare_dir(&state)?;

        let shared = directory.path().join("shared");
        fs::create_dir(&shared)?;
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o755))?;
        assert!(prepare_dir(&shared).is_err(), "other users must not access the directory");

        let link = directory.path().join("link");
        std::os::unix::fs::symlink(&state, &link)?;
        assert!(prepare_dir(&link).is_err(), "a symbolic link is not a state directory");
        Ok(())
    }
}
