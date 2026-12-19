//! Atomic file replacement shared by Profile Apply and system service installation.

use std::fs;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt, fchown};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use tempfile::Builder;

/// Permissions to use when replacing a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileMode {
    /// Keep the mode of the file being replaced. A missing file is created as a private
    /// `0600` file owned by `missing_owner`, or by the administrator when that is `None`.
    Preserve { missing_owner: Option<(u32, u32)> },
    /// Apply this mode instead.
    Fixed(u32),
}

pub struct FileAttributes {
    pub mode: u32,
    pub owner: Option<(u32, u32)>,
}

impl FileMode {
    pub fn attributes(self, path: &Path) -> Result<FileAttributes> {
        let missing_owner = match self {
            Self::Fixed(mode) => return Ok(FileAttributes { mode, owner: None }),
            Self::Preserve { missing_owner } => missing_owner,
        };
        match fs::metadata(path) {
            Ok(metadata) => Ok(FileAttributes {
                mode: metadata.mode() & 0o7777,
                owner: Some((metadata.uid(), metadata.gid())),
            }),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                Ok(FileAttributes { mode: 0o600, owner: missing_owner })
            }
            Err(error) => Err(error).with_context(|| format!("Inspect {path:?}")),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum WriteOutcome {
    Written,
    PermissionRequired,
}

pub fn write_as_user(path: &Path, contents: &[u8], mode: FileMode) -> Result<WriteOutcome> {
    let mut attributes = mode.attributes(path)?;
    attributes.owner = None;
    replace(path, contents, attributes)
}

pub fn write_as_root(path: &Path, contents: &[u8], mode: FileMode) -> Result<()> {
    ensure!(
        replace(path, contents, mode.attributes(path)?)? == WriteOutcome::Written,
        "Replacing {path:?} was refused even as root"
    );
    Ok(())
}

/// Only permission failures creating the parent, staging or replacing allow a sudo retry.
fn replace(path: &Path, contents: &[u8], attributes: FileAttributes) -> Result<WriteOutcome> {
    let parent = path.parent().context("The replaced file has no parent directory")?;
    match fs::create_dir_all(parent) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {
            return Ok(WriteOutcome::PermissionRequired);
        }
        Err(error) => return Err(error).with_context(|| format!("Create {parent:?}")),
    }
    let mut staged = match Builder::new().prefix(".mihomo-").tempfile_in(parent) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {
            return Ok(WriteOutcome::PermissionRequired);
        }
        Err(error) => return Err(error).with_context(|| format!("Stage {path:?}")),
    };
    staged.write_all(contents)?;
    // Assign ownership before restoring the mode: chown can clear permission bits.
    if let Some((uid, gid)) = attributes.owner {
        fchown(staged.as_file(), Some(uid), Some(gid))
            .with_context(|| format!("Set owner of staged file for {path:?} to {uid}:{gid}"))?;
    }
    // Widen the permissions only after the contents are complete; the file stays private
    // while a configuration with secrets is being written.
    staged.as_file().set_permissions(fs::Permissions::from_mode(attributes.mode))?;
    staged.as_file().sync_all()?;
    match staged.persist(path) {
        Ok(_) => Ok(WriteOutcome::Written),
        Err(error) if error.error.kind() == ErrorKind::PermissionDenied => {
            Ok(WriteOutcome::PermissionRequired)
        }
        Err(error) => Err(error).with_context(|| format!("Replace {path:?}")),
    }
}

#[cfg(test)]
mod tests {
    use rustix::process::geteuid;

    use super::*;

    #[test]
    fn preserve_uses_the_existing_owner_instead_of_the_creation_default() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("existing");
        fs::write(&path, b"old")?;
        let before = fs::metadata(&path)?;
        let owner = (before.uid(), before.gid());
        let mode = FileMode::Preserve { missing_owner: Some((owner.0.wrapping_add(1), owner.1)) };
        assert_eq!(mode.attributes(&path)?.owner, Some(owner));
        write_as_root(&path, b"new", mode)?;
        let after = fs::metadata(&path)?;
        assert_eq!((after.uid(), after.gid()), owner);
        assert_eq!(fs::read(path)?, b"new");
        Ok(())
    }

    #[test]
    fn ownership_failure_does_not_publish_the_staged_file() -> Result<()> {
        if geteuid().is_root() {
            return Ok(());
        }
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("existing");
        fs::write(&path, b"keep")?;
        let before = fs::metadata(&path)?;
        let attributes = FileAttributes { mode: 0o600, owner: Some((0, 0)) };
        let error = replace(&path, b"new", attributes).unwrap_err();
        assert!(error.to_string().contains("Set owner"), "{error:#}");
        assert_eq!(fs::metadata(&path)?.ino(), before.ino());
        assert_eq!(fs::read(&path)?, b"keep");
        assert_eq!(fs::read_dir(directory.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn preserving_writes_create_parent_directories_and_default_to_private_files() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let parent = directory.path().join("etc").join("mihomo");
        let path = parent.join("config.yaml");
        assert!(!parent.exists());
        let mode = FileMode::Preserve { missing_owner: None };
        assert_eq!(write_as_user(&path, b"mixed-port: 7890\n", mode)?, WriteOutcome::Written);
        assert!(parent.is_dir());
        assert_eq!(fs::read(&path)?, b"mixed-port: 7890\n");
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);

        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        assert_eq!(write_as_user(&path, b"mode: rule\n", mode)?, WriteOutcome::Written);
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o644);
        Ok(())
    }
}
