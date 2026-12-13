use std::sync::Arc;

use anyhow::{Context, Result};
use ratatui::text::Span;
use sha2::{Digest as _, Sha256};
use tempfile::NamedTempFile;

use crate::app::action::Action;
use crate::store::manage::profile::ProfileStorage;
use crate::utils::atomic_file;
use crate::utils::editor::resolve_viewer;

pub(super) struct Candidate {
    pub(super) file: NamedTempFile,
    pub(super) yaml: Arc<str>,
    pub(super) digest: [u8; 32],
    pub(super) total_lines: usize,
    pub(super) max_width: usize,
}

impl Candidate {
    pub(super) fn load(storage: &ProfileStorage, id: &str) -> Result<Self> {
        let file = storage.prepare_candidate(id)?;
        let yaml = std::fs::read_to_string(file.path())
            .context("Could not read the generated candidate")?;
        let digest = Sha256::digest(yaml.as_bytes()).into();
        let (total_lines, max_width) = yaml
            .lines()
            .fold((0, 0), |(count, width), line| (count + 1, width.max(Span::raw(line).width())));
        Ok(Self { file, yaml: yaml.into(), digest, total_lines, max_width })
    }

    pub(super) fn open_in_viewer(&self) -> Result<Action> {
        let path = self.file.path();
        atomic_file::write(path, self.yaml.as_bytes())
            .context("Could not write the candidate file")?;
        Ok(Action::SpawnExternalEditor { editor: resolve_viewer(), filepath: path.to_owned() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::manage::profile::{ProfileMetadata, ProfileSource, SourceSnapshot};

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

        let yaml = Candidate::load(&storage, &id)?.yaml;
        let yaml: yaml_serde::Value = yaml_serde::from_str(&yaml)?;
        assert_eq!(yaml["mixed-port"].as_u64(), Some(7892));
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
        let candidate = Candidate::load(&storage, &id)?;
        let path = candidate.file.path().to_owned();
        std::fs::write(&path, "modified")?;
        let action = candidate.open_in_viewer()?;
        assert!(matches!(action, Action::SpawnExternalEditor { filepath, .. } if filepath == path));
        assert_eq!(std::fs::read(&path)?, candidate.yaml.as_bytes());
        drop(candidate);
        assert!(!path.exists());
        Ok(())
    }
}
