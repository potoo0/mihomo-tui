use std::fmt;
use std::path::PathBuf;

use super::UnitName;
use crate::mihomo::{MihomoPaths, PathMatches};
use crate::ui::symbols::dot;

/// What the system service backend sees when it looks at the configured unit.
#[derive(Debug)]
pub struct ServiceStatus {
    pub unit_name: UnitName,
    /// The service manager recognizes this unit.
    pub installed: bool,
    /// `LoadState == loaded`; `None` when the unit is not installed.
    pub loaded: Option<bool>,
    /// `UnitFileState == enabled`; `None` when the unit is not installed.
    pub starts_at_boot: Option<bool>,
    /// The service manager reports a current unit with our description and expected path.
    pub managed: bool,
    /// The unit file systemd currently uses.
    pub unit_path: Option<PathBuf>,
    /// Mihomo paths extracted from the unit's effective `ExecStart`.
    pub paths: Option<MihomoPaths>,
    /// Whether the service paths match the configured paths, if known.
    pub path_matches: Option<PathMatches>,
    /// Whether the unit's data directory or `SAFE_PATHS` covers the configuration file.
    pub config_path_allowed: bool,
}

impl ServiceStatus {
    pub fn is_foreign(&self) -> bool {
        self.installed && !self.managed
    }

    pub fn unit_label(&self) -> &str {
        self.unit_path.as_deref().and_then(|path| path.to_str()).unwrap_or(self.unit_name.as_ref())
    }

    pub fn paths_match(&self) -> Option<bool> {
        self.path_matches.map(PathMatches::all_match)
    }

    pub fn paths_warning(&self) -> Option<ServicePathsWarning> {
        if self.paths_match() == Some(false) {
            Some(ServicePathsWarning::Mismatch)
        } else if self.installed && self.paths.is_none() {
            Some(ServicePathsWarning::Unknown)
        } else if self.managed && !self.config_path_allowed {
            Some(ServicePathsWarning::ConfigPathNotAllowed)
        } else {
            None
        }
    }
}

impl fmt::Display for ServiceStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Service installed: {}", self.installed)?;
        if let Some(loaded) = self.loaded {
            write!(f, "\nService loaded: {loaded}")?;
        }
        if let Some(starts_at_boot) = self.starts_at_boot {
            write!(f, "\nService starts at boot: {starts_at_boot}")?;
        }
        write!(f, "\nService managed by mihomo-tui: {}", self.managed)?;
        if let Some(path) = &self.unit_path {
            write!(f, "\nService unit: {}", path.display())?;
        }
        if let Some(paths) = &self.paths {
            write!(f, "\nService core: {}", paths.core_path.display())?;
            write!(f, "\nService data directory: {}", paths.data_dir.display())?;
            write!(f, "\nService configuration: {}", paths.config_path.display())?;
        }
        if let Some(matches) = self.paths_match() {
            write!(f, "\nService paths match configuration: {matches}")?;
        }
        if let Some(warning) = self.paths_warning() {
            write!(f, "\n{} {warning}", dot::YELLOW_LARGE)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServicePathsWarning {
    Mismatch,
    Unknown,
    ConfigPathNotAllowed,
}

impl ServicePathsWarning {
    pub fn message_key(self) -> &'static str {
        match self {
            Self::Mismatch => "service.paths_mismatch",
            Self::Unknown => "service.paths_unknown",
            Self::ConfigPathNotAllowed => "service.config_not_allowed",
        }
    }
}

impl fmt::Display for ServicePathsWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Mismatch => concat!(
                "The service unit starts Mihomo with paths that differ from manage.*. Run `",
                env!("CARGO_PKG_NAME"),
                " core install` to update it"
            ),
            Self::Unknown => "Could not determine the Mihomo paths from the service unit",
            Self::ConfigPathNotAllowed => concat!(
                "The configuration is outside the data directory and the service unit's ",
                "SAFE_PATHS does not cover it. Run `",
                env!("CARGO_PKG_NAME"),
                " core install` to update it"
            ),
        })
    }
}
