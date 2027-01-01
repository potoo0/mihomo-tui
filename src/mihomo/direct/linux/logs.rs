use std::fs::{self, File, OpenOptions};
use std::io::ErrorKind;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use time::format_description::FormatItem;
use time::macros::format_description;
use time::{OffsetDateTime, PrimitiveDateTime};

const TIMESTAMP: &[FormatItem<'static>] =
    format_description!("[year]-[month]-[day]T[hour]-[minute]-[second].[subsecond digits:3]Z");
const TIMESTAMP_LEN: usize = "2026-12-10T15-26-37.123Z".len();

/// Rotate the previous log, enforce retention and open a new private log.
pub fn rotate_and_open(path: &Path, max_archives: usize) -> Result<File> {
    let directory = path.parent().context("Mihomo log path has no parent directory")?;
    rotate_current(path, max_archives)?;
    prune_archives(directory, max_archives)?;

    OpenOptions::new()
        .create_new(true)
        .append(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("Open Mihomo log {path:?}"))
}

fn rotate_current(path: &Path, max_archives: usize) -> Result<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).with_context(|| format!("Inspect Mihomo log {path:?}")),
    };
    ensure!(metadata.is_file(), "Mihomo log {path:?} must be a regular file");
    if max_archives == 0 {
        return fs::remove_file(path).with_context(|| format!("Remove Mihomo log {path:?}"));
    }
    archive(path)
}

fn prune_archives(directory: &Path, max_archives: usize) -> Result<()> {
    let mut archives = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if let Some(key) = archive_key(&entry.file_name().to_string_lossy())
            && entry.file_type()?.is_file()
        {
            archives.push((key, entry.path()));
        }
    }
    if archives.len() <= max_archives {
        return Ok(());
    }
    if max_archives > 0 {
        archives.sort_unstable_by_key(|(key, _)| *key);
    }
    let excess = archives.len() - max_archives;
    for (_, archive) in archives.into_iter().take(excess) {
        fs::remove_file(&archive)
            .with_context(|| format!("Remove Mihomo log archive {archive:?}"))?;
    }
    Ok(())
}

/// Renames the current log to a timestamped archive, adding a numeric suffix on collision.
fn archive(path: &Path) -> Result<()> {
    let timestamp = OffsetDateTime::now_utc().format(TIMESTAMP)?;
    let mut suffix = 0;
    loop {
        let name = if suffix == 0 {
            format!("mihomo.{timestamp}.log")
        } else {
            format!("mihomo.{timestamp}-{suffix}.log")
        };
        let target = path.with_file_name(name);
        // The Direct state lock serializes archive selection and rename.
        match fs::symlink_metadata(&target) {
            Ok(_) => suffix += 1,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return fs::rename(path, &target)
                    .with_context(|| format!("Archive Mihomo log to {target:?}"));
            }
            Err(error) => {
                return Err(error).with_context(|| format!("Inspect log archive {target:?}"));
            }
        }
    }
}

/// Parses a Mihomo log archive name into its timestamp and collision suffix.
pub(super) fn archive_key(name: &str) -> Option<(PrimitiveDateTime, u64)> {
    let name = name.strip_prefix("mihomo.")?.strip_suffix(".log")?;
    let (timestamp, suffix) = name.split_at_checked(TIMESTAMP_LEN)?;
    let timestamp = PrimitiveDateTime::parse(timestamp, TIMESTAMP).ok()?;
    let suffix = if suffix.is_empty() { 0 } else { suffix.strip_prefix('-')?.parse().ok()? };
    Some((timestamp, suffix))
}

#[cfg(test)]
mod tests {
    use std::io::{self, Write};

    use super::*;

    #[test]
    fn zero_retention_skips_archiving_and_rejects_symlinks() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let current = directory.path().join("mihomo.log");
        fs::write(&current, "previous run")?;
        rotate_current(&current, 0)?;
        assert!(fs::read_dir(directory.path())?.next().is_none());

        let target = directory.path().join("unrelated");
        fs::write(&target, "keep")?;
        std::os::unix::fs::symlink(&target, &current)?;
        assert!(rotate_and_open(&current, 0).is_err());
        assert!(current.is_symlink());
        assert_eq!(fs::read_to_string(target)?, "keep");
        Ok(())
    }

    #[test]
    fn launch_rolls_the_current_log_and_prunes_only_older_mihomo_archives() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let current = root.join("mihomo.log");
        let older = root.join("mihomo.2020-01-02T03-04-05.006Z-2.log");
        let newer = root.join("mihomo.2020-01-02T03-04-05.006Z-10.log");
        let unrelated = root.join("mihomo.notes.log");
        for (path, contents) in [
            (&current, "previous run"),
            (&older, "old archive"),
            (&newer, "newer archive"),
            (&unrelated, "notes"),
        ] {
            fs::write(path, contents)?;
        }

        rotate_and_open(&current, 2)?.write_all(b"current run")?;
        assert!(!older.exists());
        assert!(newer.exists());
        assert_eq!(fs::read_to_string(&current)?, "current run");
        let archived = fs::read_dir(root)?
            .collect::<io::Result<Vec<_>>>()?
            .into_iter()
            .find(|entry| {
                entry.path() != newer && archive_key(&entry.file_name().to_string_lossy()).is_some()
            })
            .context("Find the archived previous run")?;
        assert_eq!(fs::read_to_string(archived.path())?, "previous run");

        drop(rotate_and_open(&current, 0)?);
        assert!(!newer.exists());
        assert!(!archived.path().exists());
        assert_eq!(fs::metadata(&current)?.len(), 0);
        assert_eq!(fs::read_to_string(unrelated)?, "notes");
        Ok(())
    }
}
