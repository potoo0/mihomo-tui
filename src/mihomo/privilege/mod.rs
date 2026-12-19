//! Administrator rights for Linux backends that modify system state.

mod command;
mod path;

use std::fs;
use std::io::{self, Write};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, ensure};
use rustix::process::geteuid;

pub(super) use self::command::CommandExt;
pub(super) use self::path::{
    check_directory_path, check_existing_ancestor, check_system_executable,
};
use super::BackendError;
use super::file::{FileMode, write_as_root};
use crate::utils::signal::SigintGuard;

/// How a backend performs operations that need administrator rights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Privilege {
    /// The process already runs as root.
    Root,
    /// The process runs as a user; mutations go through `sudo`.
    Sudo,
}

impl Privilege {
    pub fn detect() -> Self {
        if geteuid().is_root() { Self::Root } else { Self::Sudo }
    }

    /// Caches sudo credentials while the terminal is available.
    ///
    /// A following `sudo -n` then runs without a password prompt, so it is safe once the
    /// terminal is released or the confirmation has been answered.
    pub fn authenticate(self, guard: &SigintGuard) -> Result<(), BackendError> {
        if guard.interrupted() {
            return Err(BackendError::Cancelled);
        }
        if self == Self::Root {
            return Ok(());
        }
        let mut command = Command::new("sudo");
        command.arg("-v");
        command.preview()?;
        // Wait for sudo to finish writing to the terminal before reporting Ctrl+C.
        let status = command.status().context("Run sudo -v")?;
        if guard.interrupted() {
            return Err(BackendError::Cancelled);
        }
        if !status.success() {
            return Err(anyhow!("sudo authentication failed ({status})").into());
        }
        Ok(())
    }

    /// Builds a command to run directly as root or through non-interactive sudo.
    pub fn command(self, name: &str) -> Command {
        match self {
            Self::Root => Command::new(name),
            Self::Sudo => {
                let mut command = Command::new("sudo");
                command.arg("-n").arg("--").arg(name);
                command
            }
        }
    }

    /// Replaces `target` with `contents` as the administrator, leaving the original intact
    /// when the write fails: the contents go to a temporary file beside the target that is
    /// renamed over it.
    ///
    /// As root this happens in-process. Through sudo the same steps run as `mktemp`,
    /// `install` and `mv -T`, because the directory is not writable by this user; each
    /// command is echoed as it runs. The steps cannot be cancelled once started; Ctrl+C is
    /// kept away from them by their own process groups and recorded by the caller's guard.
    pub fn write_file(self, target: &Path, contents: &[u8], mode: FileMode) -> Result<()> {
        match self {
            Self::Root => write_as_root(target, contents, mode),
            Self::Sudo => self.write_with_sudo(target, contents, mode),
        }
    }

    /// Stage beside the target so the final rename stays on one filesystem.
    pub fn create_staged_file(self, parent: &Path) -> Result<PathBuf> {
        let output = self
            .command("mktemp")
            .arg("--")
            .arg(parent.join(".mihomo.XXXXXXXX"))
            .process_group(0)
            .checked_output()?;
        let stage = PathBuf::from(String::from_utf8(output.stdout)?.trim_end_matches('\n'));
        ensure!(stage.parent() == Some(parent), "Unexpected temporary path {stage:?}");
        Ok(stage)
    }

    fn write_with_sudo(self, target: &Path, contents: &[u8], mode: FileMode) -> Result<()> {
        writeln!(
            io::stderr(),
            "Replace {target:?} as the administrator: stage the new contents beside it, then \
             rename them into place"
        )
        .context("Display the file replacement")?;
        let parent = target.parent().context("The replaced file has no parent directory")?;
        let stage = self.create_staged_file(parent)?;
        let result = self.install_and_rename(&stage, target, contents, mode);
        if result.is_err()
            && let Err(error) = self.remove_file(&stage)
        {
            tracing::warn!(stage = %stage.display(), %error, "Could not remove the staged file");
        }
        result
    }

    /// Fills the staged file from stdin with the permissions `mode` asks for, then renames
    /// it over `target`.
    fn install_and_rename(
        self,
        stage: &Path,
        target: &Path,
        contents: &[u8],
        mode: FileMode,
    ) -> Result<()> {
        let attributes = mode.attributes(target)?;
        let mut install = self.command("install");
        install.arg("-m").arg(format!("{:04o}", attributes.mode));
        if let Some((uid, gid)) = attributes.owner {
            install.arg("-o").arg(uid.to_string()).arg("-g").arg(gid.to_string());
        }
        install.args(["-T", "--", "/dev/stdin"]).arg(stage);
        // Keep terminal Ctrl+C away from sudo and install once the write starts.
        install.process_group(0).run_with_input(contents)?;
        self.command("mv").args(["-T", "--"]).arg(stage).arg(target).process_group(0).run_checked()
    }

    /// Removes `path` as the administrator. A missing path is not an error.
    pub fn remove_file(self, path: &Path) -> Result<()> {
        match self {
            Self::Root => match fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error).with_context(|| format!("Remove {path:?}")),
            },
            Self::Sudo => {
                self.command("rm").args(["-f", "--"]).arg(path).process_group(0).run_checked()
            }
        }
    }

    /// Existing directories retain their mode and owner. Avoid sudo when no creation is needed.
    pub fn create_dir_all(self, path: &Path) -> Result<()> {
        if self == Self::Root {
            return fs::create_dir_all(path).with_context(|| format!("Create {path:?}"));
        }
        match fs::metadata(path) {
            Ok(metadata) => {
                ensure!(metadata.is_dir(), "{path:?} is not a directory");
                Ok(())
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.command("mkdir").args(["-p", "--"]).arg(path).run_checked()
            }
            Err(error) => Err(error).with_context(|| format!("Inspect {path:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    use rustix::process::{getgid, getuid};

    use super::*;

    #[test]
    fn system_command_lookup_is_left_to_the_os_or_sudo() {
        let direct = Privilege::Root.command("systemctl");
        assert_eq!(direct.get_program(), "systemctl");
        assert_eq!(direct.get_args().len(), 0);

        let elevated = Privilege::Sudo.command("systemctl");
        assert_eq!(elevated.get_program(), "sudo");
        assert!(elevated.get_args().eq(["-n", "--", "systemctl"]));
    }

    #[test]
    fn root_replaces_files_in_place_with_the_requested_permissions() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("config.yaml");
        fs::write(&path, "old configuration")?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        Privilege::Root.write_file(
            &path,
            b"new configuration",
            FileMode::Preserve { missing_owner: None },
        )?;
        assert_eq!(fs::read_to_string(&path)?, "new configuration");
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o7777, 0o600);
        Privilege::Root.write_file(&path, b"newer", FileMode::Fixed(0o644))?;
        assert_eq!(fs::read_to_string(&path)?, "newer");
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o7777, 0o644);
        // The staged file only remains when it could be renamed into place.
        assert_eq!(fs::read_dir(directory.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn fixed_mode_replaces_regular_files_and_symlinks_without_changing_their_targets() -> Result<()>
    {
        let directory = tempfile::tempdir()?;
        let original = directory.path().join("original");
        let regular = directory.path().join("regular.service");
        let link = directory.path().join("link.service");
        fs::write(&original, b"old")?;
        fs::set_permissions(&original, fs::Permissions::from_mode(0o600))?;
        fs::hard_link(&original, &regular)?;
        std::os::unix::fs::symlink(&original, &link)?;

        for path in [regular, link] {
            Privilege::Root.write_file(&path, b"new", FileMode::Fixed(0o644))?;
            let metadata = fs::symlink_metadata(&path)?;
            assert!(metadata.is_file());
            assert_eq!(metadata.mode() & 0o7777, 0o644);
            assert_eq!(fs::read(&path)?, b"new");
            assert_eq!(fs::read(&original)?, b"old");
            assert_eq!(fs::metadata(&original)?.mode() & 0o7777, 0o600);
        }
        Ok(())
    }

    #[test]
    fn a_missing_file_is_created_with_the_requested_owner() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("config.yaml");
        // The test user stands in for the user a Direct Core runs as.
        let owner = (getuid().as_raw(), getgid().as_raw());
        Privilege::Root.write_file(
            &path,
            b"new",
            FileMode::Preserve { missing_owner: Some(owner) },
        )?;
        let metadata = fs::metadata(&path)?;
        assert_eq!((metadata.uid(), metadata.gid()), owner);
        assert_eq!(metadata.permissions().mode() & 0o7777, 0o600);
        Ok(())
    }

    #[test]
    fn a_write_that_cannot_be_staged_keeps_the_original() -> Result<()> {
        // Root is not subject to the directory mode this test relies on.
        if geteuid().is_root() {
            return Ok(());
        }
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("config.yaml");
        fs::write(&path, "old configuration")?;
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o500))?;
        let result =
            Privilege::Root.write_file(&path, b"new", FileMode::Preserve { missing_owner: None });
        let fixed = Privilege::Root.write_file(&path, b"unit", FileMode::Fixed(0o644));
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700))?;
        assert!(result.is_err(), "{result:?}");
        assert!(fixed.is_err(), "{fixed:?}");
        assert_eq!(fs::read_to_string(&path)?, "old configuration");
        Ok(())
    }

    #[test]
    fn root_removes_files_idempotently() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("unit.service");
        fs::write(&path, b"[Unit]\n")?;

        // A missing file is not an error, so removing a unit that was never installed is safe.
        Privilege::Root.remove_file(&path)?;
        Privilege::Root.remove_file(&path)?;
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn directory_creation_rejects_existing_files_before_invoking_sudo() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let file = directory.path().join("file");
        fs::write(&file, b"keep")?;
        for privilege in [Privilege::Root, Privilege::Sudo] {
            privilege.create_dir_all(directory.path())?;
            assert!(privilege.create_dir_all(&file).is_err());
        }
        assert_eq!(fs::read(file)?, b"keep");
        Ok(())
    }

    #[test]
    fn root_creates_missing_directories_and_leaves_existing_ones_alone() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let existing = directory.path().join("mihomo");
        fs::create_dir(&existing)?;
        fs::set_permissions(&existing, fs::Permissions::from_mode(0o700))?;

        Privilege::Root.create_dir_all(&existing)?;
        assert_eq!(fs::metadata(&existing)?.permissions().mode() & 0o777, 0o700);

        let nested = existing.join("profiles").join("nested");
        Privilege::Root.create_dir_all(&nested)?;
        assert!(nested.is_dir());
        Ok(())
    }
}
