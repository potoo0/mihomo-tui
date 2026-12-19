//! Validate the configured Mihomo executable and directories used for privileged writes.
//! We trust the launch environment, including `PATH`, even when running as root.
//! Protecting system commands such as `sudo` and `systemctl` from PATH hijacking is
//! outside this module's scope.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};

/// Check every directory traversed by the configured path, including symlink targets.
/// Checking only the canonical path would miss a replaceable link to a trusted file.
pub fn check_system_executable(path: &Path) -> Result<PathBuf> {
    ensure!(path.is_absolute(), "Expected an absolute executable path, got {path:?}");
    let mut candidate = path.to_owned();
    // Linux permits up to 40 symlink traversals during a single path lookup.
    for _ in 0..=40 {
        let mut current = PathBuf::new();
        let mut components = candidate.components();
        while let Some(component) = components.next() {
            current.push(component);
            let metadata = fs::symlink_metadata(&current)
                .with_context(|| format!("Inspect executable path {current:?}"))?;
            if metadata.is_symlink() {
                let target = fs::read_link(&current)?;
                current.pop();
                current.push(target);
                current.extend(components);
                candidate = current;
                break;
            }
            if components.as_path().as_os_str().is_empty() {
                ensure!(
                    metadata.is_file() && metadata.mode() & 0o111 != 0 && is_protected(&metadata),
                    "Expected a root-owned executable protected from other writers, got {current:?}"
                );
                return Ok(fs::canonicalize(current)?);
            }
            check_protected_directory(&current, &metadata)?;
        }
    }
    bail!("Too many symbolic links in {path:?}")
}

fn is_protected(metadata: &fs::Metadata) -> bool {
    metadata.uid() == 0 && metadata.mode() & 0o022 == 0
}

fn check_protected_directory(directory: &Path, metadata: &fs::Metadata) -> Result<()> {
    ensure!(
        metadata.is_dir() && is_protected(metadata),
        "Expected an administrator-controlled directory, got {directory:?}"
    );
    Ok(())
}

/// Before creating missing directories, verify the nearest existing directory and its parents.
pub fn check_existing_ancestor(directory: &Path) -> Result<&Path> {
    for ancestor in directory.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                check_protected_directory(ancestor, &metadata)?;
                if let Some(parent) = ancestor.parent() {
                    check_directory_path(parent)?;
                }
                return Ok(ancestor);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error).with_context(|| format!("Inspect directory {ancestor:?}"));
            }
        }
    }
    bail!("No existing ancestor for {directory:?}")
}

/// Privileged writes must not follow symlinks.
pub fn check_directory_path(path: &Path) -> Result<()> {
    for directory in path.ancestors() {
        let metadata = fs::symlink_metadata(directory)
            .with_context(|| format!("Inspect directory {directory:?}"))?;
        check_protected_directory(directory, &metadata)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    #[test]
    fn rejects_dangling_ancestors_instead_of_skipping_them() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let link = dir.path().join("link");
        symlink(dir.path().join("missing"), &link)?;
        let error = check_existing_ancestor(&link.join("child")).unwrap_err();
        assert!(error.to_string().contains(&format!("{link:?}")));
        Ok(())
    }

    #[test]
    fn rejects_writable_ancestors_of_missing_directories() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o770))?;
        let error = check_existing_ancestor(&dir.path().join("new/subdir")).unwrap_err();
        assert!(error.to_string().contains(&format!("{:?}", dir.path())));
        Ok(())
    }
}
