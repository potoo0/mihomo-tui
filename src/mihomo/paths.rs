use std::path::{Component, Path, PathBuf};
use std::{fmt, fs};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

/// Paths of a Mihomo installation, shared by every management mode.
///
/// Configuration loading and command-line parsing resolve `.` and `..` lexically before
/// following symlinks. For example, `/opt/link/../config.yaml` means `/opt/config.yaml`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct MihomoPaths {
    /// The Mihomo executable.
    pub core_path: PathBuf,
    /// The Mihomo data directory.
    pub data_dir: PathBuf,
    /// The Mihomo configuration file.
    pub config_path: PathBuf,
}

impl fmt::Display for MihomoPaths {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "core {:?}, data directory {:?}, configuration {:?}",
            self.core_path, self.data_dir, self.config_path
        )
    }
}

impl MihomoPaths {
    pub fn resolve_relative_to(&mut self, base: &Path) -> Result<()> {
        for (key, path) in [
            ("core-path", &mut self.core_path),
            ("data-dir", &mut self.data_dir),
            ("config-path", &mut self.config_path),
        ] {
            ensure!(!path.as_os_str().is_empty(), "`manage.{key}` cannot be empty");
            if path.is_relative() {
                *path = base.join(&*path);
            }
            ensure!(
                !path.to_string_lossy().chars().any(char::is_control),
                "`manage.{key}` cannot contain control characters, got {path:?}"
            );
            *path = normalize_path(path);
        }
        Ok(())
    }

    pub(super) fn check_files(&self) -> Result<()> {
        ensure!(self.core_path.is_file(), "Mihomo executable {:?} is missing", self.core_path);
        ensure!(self.data_dir.is_dir(), "Mihomo data directory {:?} does not exist", self.data_dir);
        ensure!(
            self.config_path.is_file(),
            "Mihomo configuration {:?} is not a file",
            self.config_path
        );
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn resolve_config_path(&self) -> Result<PathBuf> {
        fs::canonicalize(&self.config_path).context("Resolve Mihomo configuration")
    }
}

// TODO: Switch to `Path::normalize_lexically` once stable. It returns an error for
// unresolved leading `..` components, which this implementation discards.
pub fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                normalized.pop();
            }
            Component::CurDir => {}
            component => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn path_resolution_rejects_empty_input_and_control_characters() {
        for (base, core, data, config, key) in [
            ("base", "", "data", "config.yaml", "core-path"),
            ("base", "mihomo", "bad\tdata", "config.yaml", "data-dir"),
            ("base", "mihomo", "data", "bad\nconfig.yaml", "config-path"),
            ("bad\nbase", "mihomo", "data", "config.yaml", "core-path"),
        ] {
            let mut paths = MihomoPaths {
                core_path: core.into(),
                data_dir: data.into(),
                config_path: config.into(),
            };
            let error = paths.resolve_relative_to(Path::new(base)).unwrap_err();
            assert!(error.to_string().contains(key), "{error}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn config_path_resolves_parent_components_before_symlinks() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let base = directory.path();
        fs::create_dir_all(base.join("other/data"))?;
        std::os::unix::fs::symlink(base.join("other/data"), base.join("link"))?;
        let mut paths = MihomoPaths {
            core_path: "mihomo".into(),
            data_dir: "link".into(),
            config_path: "link/../config.yaml".into(),
        };
        paths.resolve_relative_to(base)?;
        assert_eq!(paths.config_path, base.join("config.yaml"));

        assert!(paths.resolve_config_path().is_err());

        let target = base.join("actual.yaml");
        fs::write(&target, "")?;
        std::os::unix::fs::symlink(&target, &paths.config_path)?;
        assert_eq!(paths.resolve_config_path()?, fs::canonicalize(target)?);
        Ok(())
    }
}
