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
    _lock: FileLock,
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

    /// Collect candidates before stopping the Core. The process record normally
    /// disappears during Stop, so check for it again before offering cleanup.
    pub fn cleanup_files(&self) -> Result<Vec<PathBuf>> {
        let mut files = vec![self.record.clone(), self.trust.clone(), self.log.clone()];
        if self.data_dir.is_dir() && !self.data_dir.is_symlink() {
            for entry in fs::read_dir(&self.data_dir)? {
                let entry = entry?;
                if super::logs::archive_key(&entry.file_name().to_string_lossy()).is_some() {
                    files.push(entry.path());
                }
            }
        }
        Ok(files)
    }
}

struct FileLock {
    _file: File,
}

impl FileLock {
    fn lock(paths: &DirectPaths) -> Result<Self> {
        let file = Self::open(paths)?;
        file.lock().context("Lock Direct Mihomo state")?;
        Ok(Self { _file: file })
    }

    fn try_lock(paths: &DirectPaths) -> Result<Self> {
        let file = Self::open(paths)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(fs::TryLockError::WouldBlock) => {
                anyhow::bail!("Direct Mihomo is busy. Try again later.")
            }
            Err(fs::TryLockError::Error(error)) => Err(error).context("Lock Direct Mihomo state"),
        }
    }

    fn open(paths: &DirectPaths) -> Result<File> {
        prepare_dir(&paths.runtime_dir)?;
        Ok(OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .open(&paths.lock)?)
    }
}

impl State {
    pub fn open(paths: DirectPaths) -> Result<Self> {
        let lock = FileLock::lock(&paths)?;
        Self::new(paths, lock)
    }

    pub fn try_open(paths: DirectPaths) -> Result<Self> {
        let lock = FileLock::try_lock(&paths)?;
        Self::new(paths, lock)
    }

    /// Cleaning up another mode's leftover Direct files must never stop a live Core.
    pub fn lock_for_cleanup(paths: DirectPaths) -> Result<Self> {
        let state = Self::try_open(paths)?;
        if let Some(core) = state.load_record()? {
            ensure!(!core.process.is_alive()?, "Direct Mihomo is still running");
        }
        Ok(state)
    }

    fn new(paths: DirectPaths, lock: FileLock) -> Result<Self> {
        prepare_dir(&paths.data_dir)?;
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
    fn cleanup_selects_only_known_files_and_refuses_a_live_record() -> Result<()> {
        let directory = TempDir::new()?;
        let paths =
            DirectPaths::new(directory.path().join("runtime"), directory.path().join("data"));
        let state = State::open(paths.clone())?;
        let archive = paths.data_dir.join("mihomo.2020-01-02T03-04-05.006Z.log");
        fs::write(&archive, "")?;
        fs::write(paths.data_dir.join("mihomo.notes.log"), "")?;
        let mut core = RunningCore {
            process: ProcessRecord::read(std::process::id())?.unwrap(),
            config_path: directory.path().join("config.yaml"),
        };
        state.save_record(&core)?;
        drop(state);
        assert!(State::lock_for_cleanup(paths.clone()).is_err());

        core.process.pid = 0;
        let state = State::open(paths.clone())?;
        state.save_record(&core)?;
        drop(state);
        let _locked = State::lock_for_cleanup(paths.clone())?;
        assert_eq!(paths.cleanup_files()?, [paths.record, paths.trust, paths.log, archive]);
        Ok(())
    }

    #[test]
    fn cleanup_refuses_a_busy_lock_and_keeps_it_until_dropped() -> Result<()> {
        let directory = TempDir::new()?;
        let paths =
            DirectPaths::new(directory.path().join("runtime"), directory.path().join("data"));
        let state = State::open(paths.clone())?;
        let Err(error) = State::lock_for_cleanup(paths.clone()) else {
            panic!("Expected lock contention")
        };
        assert!(error.to_string().contains("busy"));
        drop(state);
        let cleanup = State::lock_for_cleanup(paths.clone())?;
        assert!(State::lock_for_cleanup(paths.clone()).is_err());
        drop(cleanup);
        State::lock_for_cleanup(paths.clone())?;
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
