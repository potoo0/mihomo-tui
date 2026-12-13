use std::fmt;
use std::path::PathBuf;

use anyhow::{Error as AnyhowError, Result};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::{Config, ManageConfig};

mod direct;
mod paths;
#[cfg(target_os = "linux")]
mod process;
use direct::Direct;
pub use direct::{DirectConfig, DirectPaths};
pub use paths::MihomoPaths;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BinaryIdentity {
    pub path: PathBuf,
    pub sha256: String,
    /// Display only; excluded from persistence and identity comparisons.
    #[serde(skip)]
    pub build_info: Option<String>,
}

impl PartialEq for BinaryIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path && self.sha256 == other.sha256
    }
}

impl Eq for BinaryIdentity {}

impl fmt::Display for BinaryIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}\nSHA-256: {}", self.path, self.sha256)?;
        if let Some(info) = &self.build_info {
            write!(f, "\n{info}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Error)]
pub enum BackendError {
    #[error("Confirm the Mihomo executable\n{0}")]
    ConfirmationRequired(BinaryIdentity),

    #[error("{0}")]
    Unsupported(&'static str),

    #[error(transparent)]
    Failed(#[from] AnyhowError),
}

#[derive(Debug)]
pub enum CoreStatus {
    Stopped,
    Running(u32),
    Unmanaged(u32),
}

impl fmt::Display for CoreStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped => f.write_str("Stopped"),
            Self::Running(pid) => write!(f, "Running (PID {pid})"),
            Self::Unmanaged(pid) => write!(f, "Unconfirmed Mihomo process (PID {pid})"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoreAction {
    Status,
    Start,
    Stop,
    Restart,
}

pub trait CoreBackend {
    fn run(&self, action: CoreAction) -> Result<CoreStatus, BackendError>;
}

pub trait DirectBackend: CoreBackend {
    fn new(config: DirectConfig) -> Self;
    fn trust(&self, identity: BinaryIdentity) -> Result<(), BackendError>;
}

pub enum CoreManager {
    Direct(Direct),
    Service,
}
impl CoreManager {
    pub fn new(config: &Config) -> Option<Self> {
        Some(match config.manage.as_ref()? {
            ManageConfig::Direct(direct) => Self::Direct(DirectBackend::new(direct.clone())),
            ManageConfig::Service => Self::Service,
        })
    }
    pub fn run(&self, action: CoreAction) -> Result<CoreStatus, BackendError> {
        match self {
            Self::Direct(backend) => backend.run(action),
            Self::Service => {
                Err(BackendError::Unsupported("System service management is not implemented yet"))
            }
        }
    }
    pub fn trust(&self, identity: BinaryIdentity) -> Result<(), BackendError> {
        match self {
            Self::Direct(backend) => backend.trust(identity),
            Self::Service => {
                Err(BackendError::Unsupported("System service management is not implemented yet"))
            }
        }
    }
}
