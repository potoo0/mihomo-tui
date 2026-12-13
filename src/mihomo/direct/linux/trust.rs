use std::env::home_dir;
use std::fs;
use std::io::{ErrorKind, Seek};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use anyhow::{Context, Result};
use rustix::fs::fgetxattr_query;
use rustix::io::Errno;
use rustix::process::{geteuid, getuid};

use crate::mihomo::process::Executable;
use crate::mihomo::{BackendError, BinaryIdentity};
use crate::utils::{atomic_file, go_build_info, sha256};

impl Executable {
    fn identity(&self) -> Result<BinaryIdentity> {
        let mut file = self.file();
        file.rewind()?;
        Ok(BinaryIdentity {
            path: self.path().to_owned(),
            sha256: sha256::hex_reader(&mut file)?,
            build_info: None,
        })
    }

    fn confirmation_required(&self, mut identity: BinaryIdentity) -> BackendError {
        // Build information is optional and only shown in the confirmation prompt.
        identity.build_info = go_build_info::read(&mut self.file()).ok().flatten();
        BackendError::ConfirmationRequired(identity)
    }

    /// Returns `Ok` if the executable matches the trusted record. A missing record is created
    /// only for a private user-owned executable; otherwise the caller must confirm it.
    pub(super) fn require_trust(&self, record: &Path) -> Result<(), BackendError> {
        let identity = self.identity()?;
        match fs::read(record) {
            Ok(bytes) => {
                let saved: BinaryIdentity =
                    serde_json::from_slice(&bytes).context("Read trusted Mihomo binary record")?;
                if saved == identity {
                    return Ok(());
                }
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                if self.is_private_user_executable() {
                    return save_trust(record, &identity);
                }
            }
            Err(error) => return Err(error).context("Read trusted Mihomo binary record")?,
        }
        Err(self.confirmation_required(identity))
    }

    /// Saves `confirmed` as trusted after checking it matches this executable.
    pub(super) fn approve(
        &self,
        confirmed: &BinaryIdentity,
        record: &Path,
    ) -> Result<(), BackendError> {
        let identity = self.identity()?;
        if confirmed != &identity {
            return Err(self.confirmation_required(identity));
        }
        save_trust(record, &identity)
    }

    /// Returns true if the executable is under the user's home, owned by the current user, has
    /// no setuid/setgid or group/other write bits, and has no file capabilities.
    fn is_private_user_executable(&self) -> bool {
        let uid = getuid();
        if uid.is_root() || uid != geteuid() {
            return false;
        }

        let Some(home) = home_dir().and_then(|home| fs::canonicalize(home).ok()) else {
            return false;
        };
        let Some(parent) = self.path().parent() else { return false };
        parent.starts_with(&home)
            && self.has_private_permissions(uid.as_raw())
            && has_trusted_ancestors(parent, &home, uid.as_raw())
            && self.has_no_file_capabilities()
    }

    fn has_private_permissions(&self, uid: u32) -> bool {
        self.file().metadata().is_ok_and(|file| file.uid() == uid && file.mode() & 0o6022 == 0)
    }

    /// Returns true if the executable has no `security.capability` xattr.
    fn has_no_file_capabilities(&self) -> bool {
        matches!(
            fgetxattr_query(self.file(), c"security.capability"),
            Err(Errno::NODATA | Errno::NOTSUP)
        )
    }
}

fn save_trust(record: &Path, identity: &BinaryIdentity) -> Result<(), BackendError> {
    let bytes = serde_json::to_vec(identity).context("Serialize trusted Mihomo binary record")?;
    atomic_file::write(record, &bytes)?;
    Ok(())
}

/// Check every directory up to the filesystem root. HOME itself must be user-owned.
fn has_trusted_ancestors(parent: &Path, home: &Path, uid: u32) -> bool {
    parent.ancestors().all(|dir| {
        fs::symlink_metadata(dir).is_ok_and(|dir_metadata| {
            let owner = dir_metadata.uid();
            dir_metadata.is_dir()
                && dir_metadata.mode() & 0o022 == 0
                && (owner == uid || (dir != home && owner == 0))
        })
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::Path;

    use anyhow::Result;
    use sha2::{Digest as _, Sha256};

    use super::{BackendError, BinaryIdentity, Executable, save_trust};

    /// Writes a minimal ELF with `mode` that stands in for the Mihomo executable.
    fn write_executable(path: &Path, contents: &[u8], mode: u32) -> Result<()> {
        fs::write(path, contents)?;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
        Ok(())
    }

    #[test]
    fn private_permissions_require_the_expected_owner_and_no_shared_write() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let core = directory.path().join("core");
        write_executable(&core, b"\x7fELF private", 0o755)?;
        let executable = Executable::open(&core)?;
        let uid = fs::metadata(&core)?.uid();
        assert!(executable.has_no_file_capabilities());
        assert!(executable.has_private_permissions(uid));
        assert!(!executable.has_private_permissions(uid.wrapping_add(1)));
        for mode in [0o775, 0o757] {
            fs::set_permissions(&core, fs::Permissions::from_mode(mode))?;
            assert!(!executable.has_private_permissions(uid));
        }
        Ok(())
    }

    #[test]
    fn identity_hashes_the_entire_executable() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("mihomo");
        let contents = b"\x7fELF placeholder";
        write_executable(&path, contents, 0o755)?;
        let identity = Executable::open(&path)?.identity()?;
        let sha256: String =
            Sha256::digest(contents).iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(identity.path, fs::canonicalize(&path)?);
        assert_eq!(identity.sha256, sha256);
        Ok(())
    }

    #[test]
    fn only_confirmation_loads_build_info_from_the_open_executable() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("mihomo");
        let record = directory.path().join("trusted.json");
        let mut contents = b"\x7fELF\xff Go buildinf:\x08\x02".to_vec();
        contents.extend_from_slice(&[0; 16]);
        contents.extend_from_slice(b"\x06go1.24");
        write_executable(&path, &contents, 0o775)?;
        let original = Executable::open(&path)?;
        let identity = original.identity()?;
        assert!(identity.build_info.is_none());

        // A replacement at the same path must not supply the original's build information.
        fs::rename(&path, directory.path().join("previous"))?;
        *contents.last_mut().unwrap() = b'5';
        write_executable(&path, &contents, 0o775)?;
        let Err(BackendError::ConfirmationRequired(first)) = original.require_trust(&record) else {
            panic!("expected confirmation for the original executable");
        };
        assert_eq!(first, identity);
        assert_eq!(first.build_info.as_deref(), Some("Go build: \"go1.24\""));

        let replacement = Executable::open(&path)?;
        let Err(BackendError::ConfirmationRequired(second)) = replacement.approve(&first, &record)
        else {
            panic!("expected confirmation for the replacement");
        };
        assert_ne!(first, second);
        assert_eq!(second.build_info.as_deref(), Some("Go build: \"go1.25\""));
        replacement.approve(&second, &record)?;
        replacement.require_trust(&record)?;
        Ok(())
    }

    #[test]
    fn trust_record_omits_build_info() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let record = directory.path().join("trusted.json");
        let identity = BinaryIdentity {
            path: directory.path().join("mihomo"),
            sha256: "a".repeat(64),
            build_info: Some("display only".into()),
        };
        save_trust(&record, &identity)?;
        let bytes = fs::read(record)?;
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes)?,
            serde_json::json!({ "path": identity.path, "sha256": identity.sha256 })
        );
        let saved: BinaryIdentity = serde_json::from_slice(&bytes)?;
        assert!(saved.build_info.is_none());
        assert_eq!(saved, identity);
        Ok(())
    }

    #[test]
    fn trust_needs_a_record_that_matches_this_exact_file() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let core = directory.path().join("mihomo");
        let record = directory.path().join("trusted.json");
        // Group write access requires confirmation even when TMPDIR is under HOME.
        write_executable(&core, b"\x7fELF first", 0o775)?;
        let executable = Executable::open(&core)?;

        let identity = match executable.require_trust(&record) {
            Err(BackendError::ConfirmationRequired(identity)) => identity,
            other => panic!("expected a confirmation request, got {other:?}"),
        };
        assert!(!record.exists());

        // Only the identity that was reported for confirmation can be approved.
        let mut forged = identity.clone();
        forged.sha256 = "0".repeat(64);
        assert!(matches!(
            executable.approve(&forged, &record),
            Err(BackendError::ConfirmationRequired(_))
        ));
        assert!(!record.exists());
        executable.approve(&identity, &record)?;
        executable.require_trust(&record)?;

        // The same bytes at another path are a different executable.
        let twin = directory.path().join("twin");
        fs::copy(&core, &twin)?;
        assert!(matches!(
            Executable::open(&twin)?.require_trust(&record),
            Err(BackendError::ConfirmationRequired(_))
        ));

        // Replacing the approved file invalidates the record.
        write_executable(&core, b"\x7fELF second", 0o755)?;
        let replaced = Executable::open(&core)?;
        assert!(matches!(
            replaced.require_trust(&record),
            Err(BackendError::ConfirmationRequired(_))
        ));

        // A damaged record is reported as an error, not as a confirmation request.
        fs::write(&record, "not json")?;
        assert!(matches!(replaced.require_trust(&record), Err(BackendError::Failed(_))));
        Ok(())
    }
}
