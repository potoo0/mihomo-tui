use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs};

use anyhow::{Context, Result, ensure};

use crate::config::runtime::runtime_path_for;
use crate::config::{self, Config};
#[cfg(core_manage)]
use crate::mihomo::{BackendError, CoreManager, Service, ServiceBackend, ServiceStatus};
#[cfg(core_manage)]
use crate::store::manage::applied::AppliedStorage;
use crate::utils::confirmation::confirm;
use crate::utils::signal::SigintGuard;

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error("Uninstall interrupted")]
    Interrupted,
    #[error("Uninstall incomplete")]
    Incomplete,
}

impl From<Error> for ExitCode {
    fn from(error: Error) -> Self {
        match error {
            Error::Interrupted => Self::from(130),
            Error::Incomplete => Self::FAILURE,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    #[cfg(core_manage)]
    Core,
    All,
}

pub(super) async fn run(path: Option<PathBuf>, scope: Scope) -> Result<()> {
    tokio::task::spawn_blocking(move || uninstall(path, scope))
        .await
        .context("Uninstall interrupted")?
}

fn uninstall(path: Option<PathBuf>, scope: Scope) -> Result<()> {
    let guard = SigintGuard::install().context("Handle Ctrl+C during uninstall")?;
    // An explicit path keeps config::load from creating a missing default configuration.
    let path = std::path::absolute(path.unwrap_or_else(config::get_config_path))?;
    let config = match config::load(Some(path.clone())) {
        Ok(loaded) => Some(loaded.config),
        Err(error) if scope == Scope::All => {
            eprintln!("Skipping configured Core and log paths: {error:#}");
            None
        }
        Err(error) => return Err(error),
    };

    let mut cleanup = Cleanup::default();
    let collected = cleanup.collect(&path, config.as_ref(), scope);
    let interactive = io::stdin().is_terminal();

    #[cfg(core_manage)]
    let lock_leftovers = || -> Result<_> {
        #[cfg(target_os = "linux")]
        if interactive && cleanup.clean_direct {
            return Ok(Some(crate::mihomo::DirectState::lock_for_cleanup(cleanup.direct.clone())?));
        }
        Ok(None)
    };
    #[cfg(core_manage)]
    let (direct, stopped) = match config.as_ref().and_then(CoreManager::new) {
        _ if guard.interrupted() => (None, Ok(None)),
        Some(CoreManager::Direct(backend)) => match backend.stop_for_uninstall() {
            Ok(state) => {
                println!("Mihomo stopped");
                (Some(state), Ok(None))
            }
            // Stop failures still allow TUI cleanup. Lock failures abort the entire uninstall.
            Err(error) if error.is::<BackendError>() => (None, Err(error)),
            Err(error) => return Err(error),
        },
        Some(CoreManager::Service(service)) => {
            (lock_leftovers()?, uninstall_service(&service, &guard))
        }
        None if scope == Scope::All => (lock_leftovers()?, Ok(None)),
        None => anyhow::bail!("Configure local Mihomo management"),
    };

    if guard.interrupted() {
        if let Err(error) = collected {
            eprintln!("Could not list remaining files: {error:#}");
        }
        return cleanup.interrupted();
    }
    if !interactive {
        #[cfg(core_manage)]
        stopped?;
        println!("Skipping optional file removal without an interactive terminal");
        return Ok(());
    }

    collected?;
    #[cfg(core_manage)]
    let core = {
        let _direct = direct;
        stopped.and_then(|unit| cleanup.core_files(unit.as_ref(), &guard))
    };
    let tui = if scope == Scope::All && !guard.interrupted() {
        cleanup.tui_files(&guard)
    } else {
        Ok(())
    };
    if guard.interrupted() {
        return cleanup.interrupted();
    }
    cleanup.report();
    #[cfg(core_manage)]
    core?;
    tui?;
    ensure!(cleanup.failed.is_empty(), Error::Incomplete);
    Ok(())
}

#[cfg(core_manage)]
fn uninstall_service(service: &Service, guard: &SigintGuard) -> Result<Option<ServiceStatus>> {
    let status = service.inspect_service()?;
    if !status.installed {
        println!("Mihomo service is already uninstalled");
        return Ok(None);
    }
    service.uninstall(guard)?;
    println!("Mihomo service uninstalled");
    Ok(Some(status))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    #[cfg(core_manage)]
    Management,
    #[cfg(core_manage)]
    Mihomo,
    #[cfg(core_manage)]
    Profiles,
    Tui,
    Executable,
}

impl Group {
    fn question(self) -> &'static str {
        match self {
            #[cfg(core_manage)]
            Self::Management => "Remove Core management files?",
            #[cfg(core_manage)]
            Self::Mihomo => "Remove Mihomo configuration, data directory and executable?",
            #[cfg(core_manage)]
            Self::Profiles => "Remove all Profiles and Overrides?",
            Self::Tui => "Remove mihomo-tui configuration and logs?",
            Self::Executable => "Remove the mihomo-tui executable?",
        }
    }
}

#[derive(Default)]
struct Cleanup {
    pending: Vec<(Group, Target)>,
    removed: usize,
    retained: Vec<PathBuf>,
    skipped: Vec<PathBuf>,
    failed: Vec<(PathBuf, anyhow::Error)>,
    #[cfg(all(core_manage, target_os = "linux"))]
    direct: crate::mihomo::DirectPaths,
    #[cfg(all(core_manage, target_os = "linux"))]
    clean_direct: bool,
    #[cfg(all(core_manage, target_os = "linux"))]
    core_path: Option<PathBuf>,
    unit: Option<PathBuf>,
}

impl Cleanup {
    fn collect(&mut self, path: &Path, config: Option<&Config>, scope: Scope) -> Result<()> {
        #[cfg(core_manage)]
        {
            let manage = config.and_then(|c| c.manage.as_ref());
            let applied = AppliedStorage::for_current_user();
            if scope == Scope::All
                || applied.load().is_some_and(|record| {
                    manage.is_some_and(|m| m.paths().config_path == record.config_path)
                })
            {
                self.add(Group::Management, [applied.path().to_owned()], false);
            }
            #[cfg(target_os = "linux")]
            {
                use crate::config::ManageConfig;

                self.core_path = manage.map(|m| m.paths().core_path.clone());
                if let Some(ManageConfig::Service(service)) = manage {
                    self.unit = Some(service.unit_path());
                }
                let direct_mode = matches!(manage, Some(ManageConfig::Direct(_)));
                if scope == Scope::All || direct_mode {
                    let before = self.pending.len();
                    match self.direct.cleanup_files() {
                        Ok(files) => self.add(Group::Management, files, false),
                        Err(error) => self.failed.push((self.direct.data_dir.clone(), error)),
                    }
                    self.clean_direct = direct_mode || self.pending.len() > before;
                }
            }
            if let Some(manage) = manage {
                let paths = manage.paths();
                self.add(
                    Group::Mihomo,
                    [paths.config_path.clone(), paths.core_path.clone()],
                    false,
                );
                self.add(Group::Mihomo, [paths.data_dir.clone()], true);
            }
            if scope == Scope::All {
                let dirs = config::get_project_dir();
                let data = dirs.data_local_dir();
                self.add(Group::Profiles, [data.join("profiles"), data.join("overrides")], true);
            }
        }
        if scope == Scope::All {
            let mut tui_files = vec![runtime_path_for(path), path.to_owned()];
            if let Some(log) = config.and_then(|config| config.log_file.as_ref())
                && !log.is_empty()
            {
                tui_files.push(std::path::absolute(log)?);
            }
            let executable = env::current_exe()?;
            tui_files.retain(|path| path != &executable);
            self.add(Group::Tui, tui_files, false);
            self.add(Group::Executable, [executable], false);
        }
        Ok(())
    }

    fn add(&mut self, group: Group, paths: impl IntoIterator<Item = PathBuf>, directory: bool) {
        for path in paths {
            if self.pending.iter().any(|(_, target)| target.path == path) {
                continue;
            }
            match Target::inspect(&path, directory) {
                Ok(Some(target)) => self.pending.push((group, target)),
                Ok(None) => (),
                Err(error) => self.failed.push((path, error)),
            }
        }
    }

    fn tui_files(&mut self, guard: &SigintGuard) -> Result<()> {
        #[cfg(core_manage)]
        self.ask(Group::Profiles, guard)?;
        self.ask(Group::Tui, guard)?;
        self.ask(Group::Executable, guard)?;
        if self.removed > 0 {
            // Only remove empty application directories, never arbitrary config parents.
            let dirs = config::get_project_dir();
            for directory in [dirs.config_dir(), dirs.data_local_dir()] {
                if !guard.interrupted() {
                    let _ = fs::remove_dir(directory);
                }
            }
        }
        Ok(())
    }

    #[cfg(core_manage)]
    fn core_files(
        &mut self,
        removed_unit: Option<&ServiceStatus>,
        guard: &SigintGuard,
    ) -> Result<()> {
        ensure!(
            removed_unit.is_none_or(|unit| unit.paths_match() == Some(true)),
            "Keeping Core files because the unit paths could not be matched to manage.*"
        );
        self.ask(Group::Management, guard)?;
        if guard.interrupted() {
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        if self.clean_direct {
            let _ = fs::remove_dir(&self.direct.data_dir);
        }
        self.ask(Group::Mihomo, guard)
    }

    fn ask(&mut self, group: Group, guard: &SigintGuard) -> Result<()> {
        if guard.interrupted() {
            return Ok(());
        }
        self.pending.retain(|(_, target)| target.exists());
        let mut any = false;
        for (_, target) in self.pending.iter().filter(|(g, _)| *g == group) {
            let note = if target.directory { " (all contents)" } else { "" };
            eprintln!("  {:?}{note}", target.path);
            any = true;
        }
        if !any || guard.interrupted() {
            return Ok(());
        }
        let approved = ask_user(group.question(), guard)?;
        // A config or executable can precede its data directory in the same group.
        #[cfg(target_os = "linux")]
        if approved
            && !guard.interrupted()
            && self.pending.iter().any(|(g, target)| *g == group && target.directory)
        {
            let mounts =
                fs::read("/proc/self/mountinfo").context("Read mount points before cleanup")?;
            self.skip_mounted(group, &mounts)?;
        }
        while !guard.interrupted() {
            let Some(index) = self.pending.iter().position(|(g, _)| *g == group) else { break };
            let (_, target) = &self.pending[index];
            // Earlier groups can still be pending if stopping the Core failed.
            if !approved
                || self.must_keep(&target.path)
                || self.pending[..index]
                    .iter()
                    .any(|(_, other)| overlaps(&target.path, &other.path))
            {
                let (_, target) = self.pending.remove(index);
                self.retained.push(target.path);
                continue;
            }
            // An external Core may have started at the prompt. Check once before deleting.
            #[cfg(all(core_manage, target_os = "linux"))]
            if group == Group::Mihomo
                && let Some(core) = self.core_path.take()
                && let Some(pid) = crate::mihomo::find_external(&core)?
            {
                anyhow::bail!("Keeping Mihomo files while PID {pid} is running");
            }
            if guard.interrupted() {
                break;
            }
            let (_, target) = self.pending.remove(index);
            match target.remove() {
                Ok(()) => {
                    println!("Removed {:?}", target.path);
                    self.removed += 1;
                }
                Err(error) => self.failed.push((target.path, error)),
            }
        }
        Ok(())
    }

    fn must_keep(&self, path: &Path) -> bool {
        #[cfg(all(core_manage, target_os = "linux"))]
        if self.direct.lock.starts_with(path) {
            return true;
        }
        self.retained.iter().chain(&self.skipped).any(|other| overlaps(path, other))
            || self.failed.iter().any(|(other, _)| {
                // A rejected path can contain '..'. Resolve it only for protection.
                overlaps(path, other) || other.canonicalize().is_ok_and(|p| overlaps(path, &p))
            })
    }

    #[cfg(target_os = "linux")]
    fn skip_mounted(&mut self, group: Group, mounts: &[u8]) -> Result<()> {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let mut points = Vec::new();
        for line in mounts.split(|&b| b == b'\n').filter(|line| !line.is_empty()) {
            let field = line.split(|&b| b == b' ').nth(4).context("Invalid mountinfo")?;
            let point = Path::new(OsStr::from_bytes(field));
            ensure!(point.is_absolute(), "Invalid mount point");
            points.push(point);
        }
        ensure!(!points.is_empty(), "Empty mountinfo");

        let mut blocked = Vec::new();
        for (_, target) in self.pending.iter().filter(|(g, t)| *g == group && t.directory) {
            let encoded = target
                .path
                .to_str()
                .context("Invalid directory name")?
                .replace('\\', r"\134")
                .replace(' ', r"\040")
                .replace('\t', r"\011")
                .replace('\n', r"\012");
            let path = Path::new(&encoded);
            // A separate /home or /opt partition is fine. Skip mounts within
            // the target and along the path from the application directory.
            if points.iter().any(|point| {
                point.starts_with(path)
                    || (path.starts_with(point)
                        && point.iter().any(|p| p == "mihomo" || p == "mihomo-tui"))
            }) {
                blocked.push(target.path.clone());
            }
        }
        self.pending.retain(|(g, target)| {
            if *g == group && blocked.iter().any(|dir| target.path.starts_with(dir)) {
                self.skipped.push(target.path.clone());
                return false;
            }
            true
        });
        Ok(())
    }

    fn interrupted(&self) -> Result<()> {
        eprintln!("\nUninstall interrupted.");
        self.report();
        Err(Error::Interrupted.into())
    }

    fn report(&self) {
        let mut remaining: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, target)| target.exists())
            .map(|(_, target)| target.path.as_path())
            .collect();
        if let Some(unit) = &self.unit
            && fs::symlink_metadata(unit).is_ok()
        {
            remaining.push(unit);
        }
        for (label, paths) in
            [("Retained", &self.retained), ("Skipped due to mount points", &self.skipped)]
        {
            if !paths.is_empty() {
                println!("{label}:");
                for path in paths {
                    println!("  {path:?}");
                }
            }
        }
        if !self.skipped.is_empty() {
            println!("Please review the skipped paths and remove them manually if appropriate.");
        }
        if !self.failed.is_empty() {
            eprintln!("Failed:");
            for (path, error) in &self.failed {
                match error.downcast_ref::<io::Error>() {
                    Some(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                        eprintln!("  {path:?}: Permission denied");
                    }
                    _ => eprintln!("  {path:?}: {error:#}"),
                }
            }
        }
        if !remaining.is_empty() {
            println!("Remaining files:");
            for path in &remaining {
                println!("  {path:?}");
            }
        }
        println!(
            "Cleanup: {} removed, {} skipped, {} retained, {} remaining, {} failed",
            self.removed,
            self.skipped.len(),
            self.retained.len(),
            remaining.len(),
            self.failed.len()
        );
    }
}

/// SIGINT may reach any runtime thread. Never wait indefinitely for a blocking
/// console read after the guard has already recorded a cancellation.
fn ask_user(question: &'static str, guard: &SigintGuard) -> io::Result<bool> {
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::Duration;

    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new().spawn(move || {
        let _ = sender.send(confirm(question));
    })?;
    while !guard.interrupted() {
        match receiver.recv_timeout(Duration::from_millis(50)) {
            Ok(answer) => return answer,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other("Confirmation interrupted"));
            }
        }
    }
    Ok(false)
}

fn overlaps(path: &Path, other: &Path) -> bool {
    path.starts_with(other) || other.starts_with(path)
}

/// Snapshot the actual entries shown at the prompt. A file path must never authorize
/// recursive deletion, even if a directory takes its place during confirmation.
struct Target {
    path: PathBuf,
    directory: bool,
    #[cfg(unix)]
    identity: (u64, u64),
}

impl Target {
    fn exists(&self) -> bool {
        !matches!(fs::symlink_metadata(&self.path), Err(e) if e.kind() == io::ErrorKind::NotFound)
    }

    fn inspect(path: &Path, directory: bool) -> Result<Option<Self>> {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        ensure!(
            if directory { metadata.is_dir() } else { metadata.is_file() },
            "Unexpected file type or symbolic link"
        );
        #[cfg(unix)]
        ensure!(fs::canonicalize(path)? == path, "Path contains a symbolic link or '..'");
        if directory {
            ensure!(
                !env::current_dir()?.starts_with(path),
                "Refusing to remove the working directory or its ancestor"
            );
        }
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Some(Self {
            path: path.to_owned(),
            directory,
            #[cfg(unix)]
            identity: (metadata.dev(), metadata.ino()),
        }))
    }

    fn remove(&self) -> Result<()> {
        let Some(current) = Self::inspect(&self.path, self.directory)? else { return Ok(()) };
        #[cfg(unix)]
        ensure!(current.identity == self.identity, "Replaced after confirmation");
        if current.directory {
            fs::remove_dir_all(&self.path)?;
        } else {
            fs::remove_file(&self.path)?;
        }
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn directory_cleanup_rejects_the_working_directory_and_its_ancestors() -> Result<()> {
        let cwd = env::current_dir()?;
        for path in cwd.ancestors().take(2) {
            let error = Target::inspect(path, true).err().unwrap();
            assert!(error.to_string().contains("working directory"), "{error}");
        }
        Ok(())
    }

    #[cfg(core_manage)]
    #[test]
    fn mounted_directories_and_their_files_are_skipped_together() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("mihomo");
        let data = root.join(r"my files/sub\dir");
        let config = data.join("config.yaml");
        let other = dir.path().join("core");
        fs::create_dir_all(&data)?;
        fs::write(&config, "")?;
        fs::write(&other, "")?;

        for (point, skip) in [
            (dir.path().to_owned(), false),
            (root.join("my files-old"), false),
            (root.clone(), true),
            (root.join("my files"), true),
            (data.clone(), true),
            (data.join("mount"), true),
        ] {
            let mut cleanup = Cleanup::default();
            cleanup.add(Group::Mihomo, [config.clone(), other.clone()], false);
            cleanup.add(Group::Mihomo, [data.clone()], true);
            let encoded = point.to_str().unwrap().replace('\\', r"\134").replace(' ', r"\040");
            let mounts = format!("1 0 8:1 / {encoded} rw - ext4 /dev/test rw\n");
            cleanup.skip_mounted(Group::Mihomo, mounts.as_bytes())?;
            if skip {
                assert_eq!(cleanup.skipped, [config.clone(), data.clone()]);
                assert_eq!(cleanup.pending.len(), 1);
                assert_eq!(cleanup.pending[0].1.path, other);
            } else {
                assert!(cleanup.skipped.is_empty());
                assert_eq!(cleanup.pending.len(), 3);
            }
            assert!(cleanup.failed.is_empty());
        }
        Ok(())
    }

    #[test]
    fn retained_paths_protect_parents_and_children() {
        let mut cleanup = Cleanup::default();
        cleanup.retained.push("/work/core".into());
        assert!(cleanup.must_keep(Path::new("/work")));
        assert!(cleanup.must_keep(Path::new("/work/core/config.yaml")));
        assert!(!cleanup.must_keep(Path::new("/work/core-old")));
    }

    #[test]
    fn rejected_relative_path_protects_its_parent() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let data = dir.path().join("mihomo");
        fs::create_dir(&data)?;
        fs::create_dir(dir.path().join("sub"))?;
        fs::write(data.join("tui.yaml"), "")?;
        let mut cleanup = Cleanup::default();
        cleanup.add(Group::Tui, [dir.path().join("sub/../mihomo/tui.yaml")], false);
        assert_eq!(cleanup.failed.len(), 1);
        assert!(cleanup.must_keep(&data));
        Ok(())
    }

    #[test]
    fn cleanup_refuses_links_and_replacements_and_preserves_link_targets() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let data = dir.path().join("data");
        let file = dir.path().join("keep");
        fs::create_dir(&data)?;
        fs::write(&file, "")?;
        symlink(&file, data.join("linked"))?;
        symlink(&data, dir.path().join("alias"))?;
        assert!(Target::inspect(&data.join("linked"), false).is_err());
        assert!(Target::inspect(&dir.path().join("alias"), true).is_err());
        assert!(Target::inspect(&data, false).is_err());
        assert!(Target::inspect(&file, true).is_err());

        let original = Target::inspect(&data, true)?.unwrap();
        fs::rename(&data, dir.path().join("old"))?;
        fs::create_dir(&data)?;
        assert!(original.remove().is_err());
        assert!(data.is_dir());

        let old = Target::inspect(&dir.path().join("old"), true)?.unwrap();
        old.remove()?;
        assert!(file.exists());
        Ok(())
    }
}
