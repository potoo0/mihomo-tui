use std::fs::{self, File};
use std::io::{self, ErrorKind, IsTerminal};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use tempfile::NamedTempFile;

use crate::mihomo::BackendError;
use crate::utils::confirmation::confirm_interruptible;
use crate::utils::signal::SigintGuard;

#[derive(Clone, Copy, PartialEq)]
pub struct Target(u64, u64);

fn inspect(path: &Path) -> Result<Option<Target>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(meta.is_file(), "Destination must be a regular file: {path:?}");
            Ok(Some(Target(meta.dev(), meta.ino())))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("Inspect {path:?}")),
    }
}

pub fn confirm(prompt: &str, guard: &SigintGuard) -> Result<()> {
    ensure!(io::stdin().is_terminal(), "{prompt} Confirmation requires a terminal");
    if !confirm_interruptible(prompt, || guard.interrupted())? {
        return Err(BackendError::Cancelled.into());
    }
    Ok(())
}

pub fn confirm_target(path: &Path, guard: &SigintGuard) -> Result<Option<Target>> {
    let existing = inspect(path)?;
    if existing.is_some() {
        confirm(&format!("Overwrite {path:?} with the downloaded executable?"), guard)?;
    }
    Ok(existing)
}

pub fn publish(
    mut source: File,
    target: &Path,
    existing: Option<Target>,
    guard: &SigintGuard,
) -> Result<()> {
    if guard.interrupted() {
        return Err(BackendError::Cancelled.into());
    }
    let parent = target.parent().context("Missing destination directory")?;
    let stage = fs::create_dir_all(parent).and_then(|_| NamedTempFile::new_in(parent));
    let mut stage = match stage {
        Ok(file) => file,
        #[cfg(target_os = "linux")]
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
            return super::linux::publish_as_root(source, target, existing, guard);
        }
        Err(e) => return Err(e).with_context(|| format!("Stage Mihomo in {parent:?}")),
    };
    io::copy(&mut source, &mut stage)?;
    stage.as_file().set_permissions(fs::Permissions::from_mode(0o755))?;
    check_before_publish(target, existing, guard)?;
    if existing.is_some() {
        stage.persist(target)?;
    } else {
        stage.persist_noclobber(target)?;
    }
    Ok(())
}

pub fn check_before_publish(
    target: &Path,
    existing: Option<Target>,
    guard: &SigintGuard,
) -> Result<()> {
    ensure!(inspect(target)? == existing, "Destination changed: {target:?}");
    if guard.interrupted() {
        return Err(BackendError::Cancelled.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::utils::signal::SIGINT_TEST_LOCK;

    fn source(dir: &Path) -> Result<File> {
        let path = dir.join("source");
        fs::write(&path, b"new")?;
        Ok(File::open(path)?)
    }

    #[test]
    fn installs_and_replaces_executables() -> Result<()> {
        let _lock = SIGINT_TEST_LOCK.lock().unwrap();
        let guard = SigintGuard::install()?;
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("bin/mihomo");

        publish(source(dir.path())?, &target, None, &guard)?;
        assert_eq!(fs::read(&target)?, b"new");
        assert_eq!(fs::metadata(&target)?.mode() & 0o7777, 0o755);

        fs::write(&target, b"old")?;
        let existing = inspect(&target)?;
        publish(source(dir.path())?, &target, existing, &guard)?;
        assert_eq!(fs::read(&target)?, b"new");
        assert!(inspect(&target)? != existing);
        Ok(())
    }

    #[test]
    fn rejects_directories_and_symlinks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let link = dir.path().join("link");
        symlink(dir.path().join("source"), &link)?;
        assert!(inspect(dir.path()).is_err());
        assert!(inspect(&link).is_err());
        source(dir.path())?;
        assert!(inspect(&link).is_err());
        Ok(())
    }

    #[test]
    fn preserves_files_created_or_replaced_after_confirmation() -> Result<()> {
        let _lock = SIGINT_TEST_LOCK.lock().unwrap();
        let guard = SigintGuard::install()?;
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("mihomo");
        let other = dir.path().join("other");
        for content in ["created", "replaced"] {
            let existing = inspect(&target)?;
            fs::write(&other, content)?;
            fs::rename(&other, &target)?;
            let error = publish(source(dir.path())?, &target, existing, &guard).unwrap_err();
            assert!(error.to_string().contains("Destination changed"));
            assert_eq!(fs::read_to_string(&target)?, content);
        }
        Ok(())
    }
}
