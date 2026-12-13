use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use tempfile::NamedTempFile;

/// Atomically replaces one file with the provided contents.
///
/// The parent directory must already exist.
pub fn write(path: impl AsRef<Path>, contents: &[u8]) -> Result<()> {
    let path = path.as_ref();
    let staged =
        stage(path, contents).with_context(|| format!("Could not stage {}", path.display()))?;
    persist(staged, path)
}

/// Atomically creates a file without replacing an existing destination.
pub fn create(path: impl AsRef<Path>, contents: &[u8]) -> Result<()> {
    let path = path.as_ref();
    let staged =
        stage(path, contents).with_context(|| format!("Could not stage {}", path.display()))?;
    staged
        .persist_noclobber(path)
        .map(drop)
        .with_context(|| format!("Could not create {}", path.display()))
}

/// Deletes a file or directory by first moving it into a temporary sibling directory.
///
/// The staging directory uses `staging_prefix`, so callers that scan the parent directory can
/// ignore an entry while cleanup is in progress or if cleanup fails.
pub fn delete(path: impl AsRef<Path>, staging_prefix: &str) -> Result<()> {
    let path = path.as_ref();
    let parent = parent_directory(path)?;
    let name = path.file_name().context("Atomic delete path is missing its file name")?;
    let staged = tempfile::Builder::new()
        .prefix(staging_prefix)
        .tempdir_in(parent)
        .with_context(|| format!("Could not stage {} for deletion", path.display()))?;

    match fs::rename(path, staged.path().join(name)) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if let Err(error) = staged.close() {
                tracing::warn!(path = %path.display(), %error, "Could not clean up delete staging directory");
            }
            return Ok(());
        }
        Err(error) => {
            return Err(error)
                .with_context(|| format!("Could not move {} for deletion", path.display()));
        }
    }
    if let Err(error) = staged.close() {
        tracing::warn!(path = %path.display(), %error, "Could not clean up deleted path");
    }
    Ok(())
}

/// Replaces files in insertion order and rolls back successful replacements in reverse order
/// if a later replacement fails.
///
/// Each replacement is atomic on its own. The transaction cannot make multiple filesystem
/// changes atomic across process crashes.
pub struct AtomicFileTransaction {
    replacements: Vec<Replacement>,
    backup_prefix: String,
    finished: bool,
}

impl AtomicFileTransaction {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the prefix used for temporary backups created during commit.
    pub fn with_backup_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.backup_prefix = prefix.into();
        self
    }

    /// Stages a replacement. Calls to this method determine the transaction's operation order.
    pub fn write(&mut self, path: impl AsRef<Path>, contents: &[u8]) -> Result<()> {
        let path = path.as_ref().to_path_buf();
        let staged = stage(&path, contents)
            .with_context(|| format!("Could not stage {}", path.display()))?;
        self.replacements.push(Replacement {
            path,
            staged: Some(staged),
            backup: None,
            applied: false,
        });
        Ok(())
    }

    /// Applies all staged replacements in order.
    ///
    /// If an operation fails, previously applied files are restored in reverse order. If
    /// rollback fails, the returned error includes the rollback failure and Drop retries it.
    pub fn commit(mut self) -> Result<()> {
        let mut operation_error = None;
        let backup_prefix = &self.backup_prefix;
        for replacement in &mut self.replacements {
            let result = (|| {
                replacement.backup = backup(&replacement.path, backup_prefix)?;
                let staged = replacement
                    .staged
                    .take()
                    .context("Missing staged file in atomic file transaction")?;
                persist(staged, &replacement.path)?;
                replacement.applied = true;
                Ok(())
            })();
            if let Err(error) = result {
                operation_error = Some(error);
                break;
            }
        }

        if let Some(error) = operation_error {
            return match self.rollback() {
                Ok(()) => {
                    self.finished = true;
                    self.cleanup_backups();
                    Err(error)
                }
                Err(rollback_error) => {
                    Err(error.context(format!("Rollback failed: {rollback_error:#}")))
                }
            };
        }

        self.finished = true;
        self.cleanup_backups();
        Ok(())
    }

    fn cleanup_backups(&mut self) {
        for replacement in &mut self.replacements {
            if let Some(backup) = replacement.backup.take()
                && let Err(error) = backup.close()
            {
                tracing::warn!(path = %replacement.path.display(), %error, "Could not remove atomic file backup");
            }
        }
    }

    fn rollback(&mut self) -> Result<()> {
        let mut failures = Vec::new();
        for replacement in self.replacements.iter_mut().rev() {
            if !replacement.applied {
                continue;
            }

            let result = match replacement.backup.take() {
                Some(backup) => match backup.persist(&replacement.path) {
                    Ok(_) => Ok(()),
                    Err(error) => {
                        replacement.backup = Some(error.file);
                        Err(error.error)
                    }
                },
                None => match fs::remove_file(&replacement.path) {
                    Ok(()) => Ok(()),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                    Err(error) => Err(error),
                },
            };

            match result {
                Ok(()) => replacement.applied = false,
                Err(error) => failures.push(format!("{}: {error}", replacement.path.display())),
            }
        }

        if failures.is_empty() {
            Ok(())
        } else {
            Err(anyhow::anyhow!(
                "Could not restore {} file(s) in atomic file transaction: {}",
                failures.len(),
                failures.join("; ")
            ))
        }
    }
}

impl Default for AtomicFileTransaction {
    fn default() -> Self {
        Self { replacements: Vec::new(), backup_prefix: ".atomicbak-".to_owned(), finished: false }
    }
}

impl Drop for AtomicFileTransaction {
    fn drop(&mut self) {
        if self.finished {
            return;
        }

        if let Err(error) = self.rollback() {
            for replacement in &mut self.replacements {
                if !replacement.applied {
                    continue;
                }
                let backup_path = replacement.backup.as_mut().map(|backup| {
                    backup.disable_cleanup(true);
                    backup.path().display().to_string()
                });
                tracing::error!(
                    path = %replacement.path.display(),
                    backup = backup_path.as_deref().unwrap_or("none"),
                    %error,
                    "Could not roll back atomic file transaction"
                );
            }
        }
    }
}

struct Replacement {
    path: PathBuf,
    staged: Option<NamedTempFile>,
    backup: Option<NamedTempFile>,
    applied: bool,
}

fn stage(path: &Path, contents: &[u8]) -> Result<NamedTempFile> {
    let directory = parent_directory(path)?;
    let mut file =
        NamedTempFile::new_in(directory).context("Could not create staged atomic file")?;
    file.write_all(contents).context("Could not write staged atomic file")?;
    file.as_file().sync_all().context("Could not sync staged atomic file")?;
    Ok(file)
}

fn persist(staged: NamedTempFile, path: &Path) -> Result<()> {
    staged.persist(path).map(drop).with_context(|| format!("Could not replace {}", path.display()))
}

fn backup(path: &Path, prefix: &str) -> Result<Option<NamedTempFile>> {
    match fs::metadata(path) {
        Ok(_) => {
            let directory = parent_directory(path)?;
            let mut builder = tempfile::Builder::new();
            builder.prefix(prefix);
            let file =
                builder.tempfile_in(directory).context("Could not create atomic file backup")?;
            fs::copy(path, file.path())
                .with_context(|| format!("Could not copy the previous file {}", path.display()))?;
            file.as_file().sync_all().context("Could not sync atomic file backup")?;
            Ok(Some(file))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("Could not inspect {}", path.display())),
    }
}

fn parent_directory(path: &Path) -> Result<&Path> {
    path.parent()
        .filter(|directory| !directory.as_os_str().is_empty())
        .or_else(|| path.parent().map(|_| Path::new(".")))
        .context("Atomic file path is missing its parent directory")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_replaces_existing_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("runtime.yaml");
        fs::write(&path, "old: value").unwrap();

        write(&path, b"new: value").unwrap();

        assert_eq!(fs::read(&path).unwrap(), b"new: value");
    }

    #[test]
    fn write_fails_when_parent_directory_is_missing() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("missing").join("runtime.yaml");

        assert!(write(&path, b"new: value").is_err());
        assert!(!path.exists());
    }

    #[test]
    fn transaction_applies_replacements_in_order() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("profile.yaml");
        let metadata_path = directory.path().join("metadata.yaml");
        fs::write(&path, "initial").unwrap();

        let mut transaction = AtomicFileTransaction::new();
        transaction.write(&path, b"first").unwrap();
        transaction.write(&path, b"second").unwrap();
        transaction.write(&metadata_path, b"name: Example").unwrap();
        transaction.commit().unwrap();

        assert_eq!(fs::read(&path).unwrap(), b"second");
        assert_eq!(fs::read(&metadata_path).unwrap(), b"name: Example");
    }

    #[test]
    fn dropping_uncommitted_transaction_discards_staged_writes() {
        let directory = tempfile::tempdir().unwrap();
        let existing = directory.path().join("existing.yaml");
        let created = directory.path().join("created.yaml");
        fs::write(&existing, "original").unwrap();

        {
            let mut transaction = AtomicFileTransaction::new();
            transaction.write(&existing, b"replacement").unwrap();
            transaction.write(&created, b"new file").unwrap();
        }

        assert_eq!(fs::read(&existing).unwrap(), b"original");
        assert!(!created.exists());
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn failed_transaction_rolls_back_in_reverse_order() {
        let directory = tempfile::tempdir().unwrap();
        let existing = directory.path().join("existing.yaml");
        let created = directory.path().join("created.yaml");
        let blocked = directory.path().join("blocked.yaml");
        fs::write(&existing, "original").unwrap();

        let mut transaction = AtomicFileTransaction::new();
        transaction.write(&existing, b"first update").unwrap();
        transaction.write(&existing, b"second update").unwrap();
        transaction.write(&created, b"new file").unwrap();
        transaction.write(&blocked, b"cannot replace directory").unwrap();
        fs::create_dir(&blocked).unwrap();

        assert!(transaction.commit().is_err());
        assert_eq!(fs::read(&existing).unwrap(), b"original");
        assert!(!created.exists());
        assert!(blocked.is_dir());
    }
}
