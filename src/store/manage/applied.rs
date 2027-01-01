use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::get_project_dir;
use crate::utils::{atomic_file, sha256};

/// The configuration file a Profile Apply wrote last, so the applied Profile can be marked.
///
/// The record belongs to the user like the Profiles do. A configuration file shared with other
/// users is classified by its digest, never by trusting the record alone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedRecord {
    pub profile: String,
    /// Kept so the Profile can still be named after it is deleted.
    pub name: String,
    /// SHA-256 of the written YAML as lowercase hex.
    pub sha256: String,
    /// The `manage.config-path` the Apply wrote.
    pub config_path: PathBuf,
    /// Whether the running Core reloaded the written file.
    pub reloaded: bool,
    /// Unix timestamp of the Apply, in seconds.
    pub applied_at: i64,
}

/// How the recorded Apply relates to the configuration file it wrote and to the Profile that
/// produced it, as they are now. Variants follow the order the Service page shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppliedState {
    /// No Apply targeted the current `manage.config-path`.
    None,
    /// The file still has the written digest. `candidate_changed` is set when applying the
    /// Profile again would write different YAML.
    Applied {
        record: AppliedRecord,
        candidate_changed: bool,
    },
    /// The file no longer has the written digest.
    FileChanged(AppliedRecord),
    FileMissing(AppliedRecord),
    FileUnreadable(AppliedRecord),
    /// The file still has the written digest, but the Profile that produced it is gone.
    ProfileRemoved(AppliedRecord),
}

#[derive(Clone)]
pub struct AppliedStorage {
    path: PathBuf,
}

impl AppliedStorage {
    pub fn new(root: PathBuf) -> Self {
        Self { path: root.join("applied.json") }
    }

    pub fn for_current_user() -> Self {
        Self::new(get_project_dir().data_local_dir().to_path_buf())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The last Apply, or `None` when there is no readable record.
    pub fn load(&self) -> Option<AppliedRecord> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return None,
            Err(error) => {
                tracing::warn!(
                    path = %self.path.display(),
                    error = %format_args!("{error:#}"),
                    "Could not read the applied Profile record"
                );
                return None;
            }
        };
        match serde_json::from_slice(&bytes) {
            Ok(record) => Some(record),
            Err(error) => {
                tracing::warn!(
                    path = %self.path.display(),
                    %error,
                    "Ignoring the damaged applied Profile record"
                );
                None
            }
        }
    }

    pub fn save(&self, record: &AppliedRecord) -> Result<()> {
        let bytes =
            serde_json::to_vec_pretty(record).context("Could not serialize the applied Profile")?;
        atomic_file::write(&self.path, &bytes)
    }
}

/// Classifies `record` against the configuration file and the recorded Profile.
///
/// `profile_exists` is whether the Profile is still among the scanned ones, and
/// `candidate_digest` is the digest of what an Apply of it writes now.
pub fn verify(
    record: AppliedRecord,
    config_path: &Path,
    profile_exists: bool,
    candidate_digest: Option<String>,
) -> AppliedState {
    if record.config_path != config_path {
        return AppliedState::None;
    }
    let digest = match sha256::hex_file(config_path) {
        Ok(digest) => digest,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return AppliedState::FileMissing(record);
        }
        Err(_) => return AppliedState::FileUnreadable(record),
    };
    if digest != record.sha256 {
        return AppliedState::FileChanged(record);
    }
    if !profile_exists {
        return AppliedState::ProfileRemoved(record);
    }
    let candidate_changed = candidate_digest.as_deref() != Some(record.sha256.as_str());
    AppliedState::Applied { record, candidate_changed }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(config_path: &Path, sha256: &str) -> AppliedRecord {
        AppliedRecord {
            profile: "profile-id".into(),
            name: "Example".into(),
            sha256: sha256.into(),
            config_path: config_path.to_path_buf(),
            reloaded: true,
            applied_at: 0,
        }
    }

    #[test]
    fn record_round_trips_through_json() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let storage = AppliedStorage::new(directory.path().to_path_buf());
        assert!(storage.load().is_none());

        let config = directory.path().join("config.yaml");
        let saved = record(&config, "abc");
        storage.save(&saved)?;
        assert_eq!(storage.load(), Some(saved));
        let json = fs::read_to_string(&storage.path)?;
        assert!(json.contains("\"applied_at\": 0"), "{json}");
        Ok(())
    }

    #[test]
    fn damaged_records_are_ignored() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let storage = AppliedStorage::new(directory.path().to_path_buf());
        fs::write(&storage.path, "not json")?;
        assert!(storage.load().is_none());
        Ok(())
    }

    #[test]
    fn verify_classifies_the_file_and_the_profile() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let config = directory.path().join("config.yaml");
        assert!(sha256::hex_file(&config).is_err());

        fs::write(&config, "mixed-port: 7890\n")?;
        let digest = sha256::hex_file(&config)?;
        let saved = record(&config, &digest);
        assert_eq!(
            verify(saved.clone(), &config, true, Some(digest.clone())),
            AppliedState::Applied { record: saved.clone(), candidate_changed: false }
        );
        for candidate in [Some("other".to_owned()), None] {
            assert_eq!(
                verify(saved.clone(), &config, true, candidate),
                AppliedState::Applied { record: saved.clone(), candidate_changed: true }
            );
        }
        assert_eq!(
            verify(saved.clone(), &config, false, None),
            AppliedState::ProfileRemoved(saved.clone())
        );

        let other = directory.path().join("other.yaml");
        assert_eq!(verify(record(&other, &digest), &config, true, None), AppliedState::None);

        fs::write(&config, "mixed-port: 7891\n")?;
        assert_eq!(
            verify(saved.clone(), &config, true, None),
            AppliedState::FileChanged(saved.clone())
        );

        // Root reads any file, so the permission cannot make it unreadable.
        #[cfg(unix)]
        // SAFETY: getuid has no preconditions.
        if unsafe { libc::getuid() } != 0 {
            use std::os::unix::fs::PermissionsExt as _;

            let mut permissions = fs::metadata(&config)?.permissions();
            permissions.set_mode(0o000);
            fs::set_permissions(&config, permissions)?;
            assert_eq!(
                verify(saved.clone(), &config, true, None),
                AppliedState::FileUnreadable(saved.clone())
            );
        }

        fs::remove_file(&config)?;
        assert_eq!(
            verify(saved, &config, true, None),
            AppliedState::FileMissing(record(&config, &digest))
        );
        Ok(())
    }
}
