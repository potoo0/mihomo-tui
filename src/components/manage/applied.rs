#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;

use time::OffsetDateTime;

use super::profile::current_digest;
use crate::config::{Config, MihomoApiConfig};
use crate::store::manage::applied::{self, AppliedRecord, AppliedState, AppliedStorage};
use crate::store::manage::profile::ProfileStorage;
use crate::utils::sha256;

#[derive(Debug, PartialEq, Eq)]
pub enum ApplyDecision {
    Apply,
    Unchanged,
    Reassigned,
}

/// Tracks the Profile an Apply wrote last: the record, the configuration file it targets, and
/// what the recorded Profile produces now.
pub struct AppliedProfile {
    api: MihomoApiConfig,
    /// `None` without a managed Core, when nothing can be applied or recorded.
    config_path: Option<PathBuf>,
    profile_storage: ProfileStorage,
    storage: AppliedStorage,
}

impl AppliedProfile {
    pub fn new(config: &Config) -> Self {
        Self {
            api: config.mihomo.clone(),
            config_path: config.manage.as_ref().map(|manage| manage.paths().config_path.clone()),
            profile_storage: ProfileStorage::for_current_user(),
            storage: AppliedStorage::for_current_user(),
        }
    }

    /// The same tracker with its files under `root`.
    #[cfg(test)]
    pub fn with_root(root: &Path, config: &Config) -> Self {
        Self {
            profile_storage: ProfileStorage::new(root.to_path_buf()),
            storage: AppliedStorage::new(root.to_path_buf()),
            ..Self::new(config)
        }
    }

    /// Classifies the record against the configuration file and the recorded Profile.
    pub fn refresh(&self) -> AppliedState {
        let Some(config_path) = &self.config_path else { return AppliedState::None };
        self.storage.load().map_or(AppliedState::None, |record| {
            let exists = self.profile_storage.exists(&record.profile);
            let candidate = current_digest(&self.profile_storage, &record.profile, &self.api);
            applied::verify(record, config_path, exists, candidate)
        })
    }

    /// Records the Apply of `profile` that wrote `sha256`, and returns whether there is a
    /// managed configuration to record for.
    pub fn record(&self, profile: &str, name: &str, sha256: String, reloaded: bool) -> bool {
        let Some(config_path) = &self.config_path else { return false };
        self.save(&AppliedRecord {
            profile: profile.to_owned(),
            name: name.to_owned(),
            sha256,
            config_path: config_path.clone(),
            reloaded,
            applied_at: OffsetDateTime::now_utc().unix_timestamp(),
        });
        true
    }

    /// The Core read the written file when it started, so a skipped reload is no longer pending.
    pub fn mark_reloaded(&self) {
        let Some(path) = &self.config_path else { return };
        let Some(mut record) = self.storage.load() else { return };
        if !record.reloaded && record.config_path == *path {
            record.reloaded = true;
            self.save(&record);
        }
    }

    /// Skip only a completed Apply to this file. Identical output can transfer the
    /// marker to another Profile without changing the original write time.
    pub fn check_apply(&self, profile: &str, name: &str, digest: &str) -> ApplyDecision {
        let Some(path) = &self.config_path else { return ApplyDecision::Apply };
        let Some(mut record) = self.storage.load() else { return ApplyDecision::Apply };
        if record.config_path != *path
            || !record.reloaded
            || record.sha256 != digest
            || sha256::hex_file(path).ok().as_deref() != Some(digest)
        {
            return ApplyDecision::Apply;
        }
        if record.profile == profile && record.name == name {
            return ApplyDecision::Unchanged;
        }
        record.profile = profile.to_owned();
        record.name = name.to_owned();
        self.save(&record);
        ApplyDecision::Reassigned
    }

    /// Saves the record; a failure does not affect the Apply it belongs to.
    fn save(&self, record: &AppliedRecord) {
        if let Err(error) = self.storage.save(record) {
            tracing::warn!(
                profile_id = %record.profile,
                error = %format_args!("{error:#}"),
                "Could not record the applied Profile"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_config;

    #[test]
    fn skipping_requires_a_completed_apply_to_the_same_unchanged_file() -> anyhow::Result<()> {
        let data = tempfile::tempdir()?;
        let mut tracker = AppliedProfile::with_root(data.path(), &default_config()?);
        let path = data.path().join("runtime.yaml");
        std::fs::write(&path, "mode: rule")?;
        let digest = sha256::hex_file(&path)?;
        tracker.config_path = Some(path.clone());
        let check = |tracker: &AppliedProfile| tracker.check_apply("id", "Example", &digest);
        assert_eq!(check(&tracker), ApplyDecision::Apply);
        tracker.record("id", "Example", digest.clone(), false);
        assert_eq!(check(&tracker), ApplyDecision::Apply);
        tracker.mark_reloaded();
        assert_eq!(check(&tracker), ApplyDecision::Unchanged);
        assert_eq!(tracker.check_apply("id", "Example", "different"), ApplyDecision::Apply);

        let other = data.path().join("other.yaml");
        std::fs::copy(&path, &other)?;
        tracker.config_path = Some(other);
        assert_eq!(check(&tracker), ApplyDecision::Apply);
        tracker.config_path = Some(path.clone());
        std::fs::write(&path, "mode: direct")?;
        assert_eq!(check(&tracker), ApplyDecision::Apply);
        Ok(())
    }

    #[test]
    fn identical_output_transfers_the_marker_without_changing_the_write_time() -> anyhow::Result<()>
    {
        let data = tempfile::tempdir()?;
        let mut tracker = AppliedProfile::with_root(data.path(), &default_config()?);
        let path = data.path().join("runtime.yaml");
        std::fs::write(&path, "mode: rule")?;
        let digest = sha256::hex_file(&path)?;
        tracker.config_path = Some(path.clone());
        let mut record = AppliedRecord {
            profile: "old".into(),
            name: "Old".into(),
            config_path: path,
            sha256: digest.clone(),
            reloaded: true,
            applied_at: 123,
        };
        tracker.storage.save(&record)?;
        assert_eq!(tracker.check_apply("new", "New", &digest), ApplyDecision::Reassigned);
        record.profile = "new".into();
        record.name = "New".into();
        assert_eq!(tracker.storage.load(), Some(record));
        assert_eq!(tracker.check_apply("new", "New", &digest), ApplyDecision::Unchanged);
        Ok(())
    }
}
