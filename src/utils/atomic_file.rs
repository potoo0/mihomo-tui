use std::io::Write;
use std::path::Path;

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

fn parent_directory(path: &Path) -> Result<&Path> {
    path.parent()
        .filter(|directory| !directory.as_os_str().is_empty())
        .or_else(|| path.parent().map(|_| Path::new(".")))
        .context("Atomic file path is missing its parent directory")
}

#[cfg(test)]
mod tests {
    use std::fs;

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
}
