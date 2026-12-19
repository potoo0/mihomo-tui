use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

use crate::mihomo::privilege::check_system_executable;

/// An opened, unprivileged Linux ELF executable.
pub struct Executable {
    path: PathBuf,
    file: File,
}

impl Executable {
    pub fn open(path: &Path) -> Result<Self> {
        let path = fs::canonicalize(path)
            .with_context(|| format!("Resolve Mihomo executable at {path:?}"))?;
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
            .with_context(|| format!("Open {path:?}"))?;
        let metadata = file.metadata()?;
        ensure!(metadata.is_file(), "{path:?} must be a regular file");
        let permissions = metadata.permissions().mode();
        ensure!(permissions & 0o111 != 0, "{path:?} is not executable");
        ensure!(permissions & 0o6000 == 0, "{path:?} has setuid or setgid permissions");

        let mut magic = [0; 4];
        file.read_exact(&mut magic).context("Read Mihomo ELF magic")?;
        ensure!(&magic == b"\x7fELF", "{path:?} does not have an ELF header");

        Ok(Self { path, file })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file(&self) -> &File {
        &self.file
    }

    /// systemd resolves the configured path on every start, long after installation.
    pub fn open_for_service(path: &Path) -> Result<Self> {
        let path = check_system_executable(path)?;
        Self::open(&path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes a minimal ELF with `mode` that stands in for the Mihomo executable.
    fn write_executable(path: &Path, contents: &[u8], mode: u32) -> Result<()> {
        fs::write(path, contents)?;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
        Ok(())
    }

    #[test]
    fn open_accepts_only_regular_unprivileged_executables() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("mihomo");
        let contents = b"\x7fELF placeholder";

        assert!(Executable::open(&path).is_err(), "missing file");
        assert!(Executable::open(directory.path()).is_err(), "directory");
        write_executable(&path, b"#!/bin/sh\n", 0o755)?;
        assert!(Executable::open(&path).is_err(), "not an ELF");
        write_executable(&path, contents, 0o644)?;
        assert!(Executable::open(&path).is_err(), "not executable");
        for mode in [0o4755, 0o2755] {
            write_executable(&path, contents, mode)?;
            assert!(Executable::open(&path).is_err(), "setuid or setgid");
        }

        write_executable(&path, contents, 0o755)?;
        let executable = Executable::open(&path)?;
        assert_eq!(executable.path(), fs::canonicalize(&path)?);
        assert!(Executable::open_for_service(&path).is_err(), "user-controlled directory");
        Ok(())
    }
}
