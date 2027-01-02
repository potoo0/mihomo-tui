use std::io::Write;
use std::sync::Arc;

use anyhow::{Context, Result};
use ratatui::text::Span;
use tempfile::TempPath;

use crate::app::action::Action;
use crate::config::MihomoApiConfig;
use crate::mihomo::endpoint;
use crate::store::manage::profile::ProfileStorage;
use crate::utils::editor::resolve_viewer;
use crate::utils::{atomic_file, sha256};

pub(super) struct Candidate {
    path: TempPath,
    pub(super) yaml: Arc<str>,
    /// Lowercase hex SHA-256 of `yaml`.
    pub(super) digest: String,
    pub(super) total_lines: usize,
    pub(super) max_width: usize,
    pub(super) unprotected_api: bool,
}

impl Candidate {
    pub(super) fn load(storage: &ProfileStorage, id: &str, api: &MihomoApiConfig) -> Result<Self> {
        let (yaml, unprotected_api) = compose(storage, id, api)?;
        let mut file = tempfile::Builder::new()
            .prefix("mihomo-profile-candidate-")
            .suffix(".yaml")
            .tempfile()
            .context("Could not create the candidate file")?;
        file.write_all(yaml.as_bytes()).context("Could not write the candidate file")?;
        // Close the handle so Windows can replace the file when reopening the viewer.
        let path = file.into_temp_path();
        let digest = sha256::hex(yaml.as_bytes());
        let (total_lines, max_width) = yaml
            .lines()
            .fold((0, 0), |(count, width), line| (count + 1, width.max(Span::raw(line).width())));
        Ok(Self { path, yaml: yaml.into(), digest, total_lines, max_width, unprotected_api })
    }

    pub(super) fn open_in_viewer(&self) -> Result<Action> {
        atomic_file::write(&self.path, self.yaml.as_bytes())
            .context("Could not write the candidate file")?;
        Ok(Action::SpawnExternalEditor {
            editor: resolve_viewer(),
            filepath: self.path.to_path_buf(),
        })
    }
}

/// The YAML Apply writes and whether its API listener warrants a warning.
fn compose(storage: &ProfileStorage, id: &str, api: &MihomoApiConfig) -> Result<(String, bool)> {
    let config = storage.compose_candidate(id)?;
    let config =
        endpoint::inject(config, api).context("Could not inject the Mihomo API endpoint")?;
    let yaml = yaml_serde::to_string(&config).context("Could not render the Profile candidate")?;
    Ok((yaml, endpoint::has_unprotected_wildcard(&config)))
}

/// The digest of what an Apply of Profile `id` writes now, or `None` when it cannot be composed.
pub fn current_digest(storage: &ProfileStorage, id: &str, api: &MihomoApiConfig) -> Option<String> {
    let (yaml, _) = compose(storage, id, api).ok()?;
    Some(sha256::hex(yaml.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::manage::profile::{ProfileMetadata, ProfileSource, SourceSnapshot};

    #[test]
    fn current_digest_matches_the_preview_with_the_injected_endpoint() -> Result<()> {
        let data = tempfile::tempdir()?;
        let storage = ProfileStorage::new(data.path().to_path_buf());
        let id = storage.create(
            &ProfileMetadata {
                name: "Example".into(),
                source: ProfileSource::File { path: data.path().join("input.yaml") },
                overrides: Vec::new(),
            },
            &SourceSnapshot::try_from(b"mixed-port: 7890\n".to_vec())?,
        )?;
        let api = MihomoApiConfig { endpoint: "http://127.0.0.1:9090".parse()?, secret: None };
        let (yaml, _) = compose(&storage, &id, &api)?;
        let config: yaml_serde::Value = yaml_serde::from_str(&yaml)?;
        assert_eq!(config["mixed-port"].as_u64(), Some(7890));
        assert_eq!(config["external-controller"].as_str(), Some("127.0.0.1:9090"));
        let preview = Candidate::load(&storage, &id, &api)?;
        assert!(!preview.unprotected_api);
        assert_eq!(&*preview.yaml, yaml);
        assert_eq!(current_digest(&storage, &id, &api), Some(sha256::hex_file(&preview.path)?));
        Ok(())
    }
    #[test]
    fn compose_uses_saved_bindings_in_order() -> Result<()> {
        let data = tempfile::tempdir()?;
        let storage = ProfileStorage::new(data.path().to_path_buf());
        let overrides = storage.override_storage();
        let first = overrides.create(&yaml_serde::from_str(
            "name: First\noverrides: {mixed-port: 7891}\nrules: {prepend: ['DOMAIN,example.test,DIRECT']}",
        )?)?;
        let last = overrides
            .create(&yaml_serde::from_str("name: Last\noverrides: {mixed-port: 7892}")?)?;
        let snapshot =
            SourceSnapshot::try_from(b"mixed-port: 7890\nrules: ['MATCH,REJECT']\n".to_vec())?;
        let id = storage.create(
            &ProfileMetadata {
                name: "Example".into(),
                source: ProfileSource::File { path: data.path().join("missing-original.yaml") },
                overrides: Vec::new(),
            },
            &snapshot,
        )?;
        storage.update_overrides(&id, vec![first, last])?;

        let api = MihomoApiConfig {
            endpoint: "http://127.0.0.1:9090".parse()?,
            secret: Some("sample-value".into()),
        };
        let (yaml, _) = compose(&storage, &id, &api)?;
        let yaml: yaml_serde::Value = yaml_serde::from_str(&yaml)?;
        assert_eq!(yaml["mixed-port"].as_u64(), Some(7892));
        assert_eq!(yaml["secret"].as_str(), Some("sample-value"));
        assert_eq!(yaml["rules"][0].as_str(), Some("DOMAIN,example.test,DIRECT"));
        assert_eq!(yaml["rules"][1].as_str(), Some("MATCH,REJECT"));

        Ok(())
    }

    #[test]
    fn reopening_the_viewer_restores_the_original_preview() -> Result<()> {
        let data = tempfile::tempdir()?;
        let storage = ProfileStorage::new(data.path().to_path_buf());
        let id = storage.create(
            &ProfileMetadata {
                name: "Example".into(),
                source: ProfileSource::File { path: data.path().join("input.yaml") },
                overrides: Vec::new(),
            },
            &SourceSnapshot::try_from(b"mixed-port: 7890\n".to_vec())?,
        )?;
        let api = MihomoApiConfig { endpoint: "http://127.0.0.1:9090".parse()?, secret: None };
        let candidate = Candidate::load(&storage, &id, &api)?;
        let path = candidate.path.to_path_buf();
        std::fs::write(&path, "modified")?;
        let action = candidate.open_in_viewer()?;
        assert!(matches!(action, Action::SpawnExternalEditor { filepath, .. } if filepath == path));
        assert_eq!(std::fs::read(&path)?, candidate.yaml.as_bytes());
        drop(candidate);
        assert!(!path.exists());
        Ok(())
    }
}
