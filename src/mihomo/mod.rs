use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Error as AnyhowError, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::{Config, ManageConfig, MihomoApiEndpoint};

#[derive(Clone)]
pub struct MihomoApiConfig {
    endpoint: MihomoApiEndpoint,
    secret: Option<String>,
}

impl From<&Config> for MihomoApiConfig {
    fn from(config: &Config) -> Self {
        Self { endpoint: config.mihomo_api.clone(), secret: config.mihomo_secret.clone() }
    }
}

mod apply;
mod direct;
pub mod download;
#[cfg(target_os = "linux")]
mod file;
mod paths;
#[cfg(target_os = "linux")]
mod privilege;
#[cfg(target_os = "linux")]
mod process;
#[cfg(target_os = "linux")]
mod protected_profile;
mod service;

pub use apply::{ApplyEvent, ApplyProfile, ApplyStep};
use direct::Direct;
pub use direct::{DirectConfig, DirectPaths};
pub use paths::{MihomoPaths, PathMatches};
#[cfg(target_os = "linux")]
pub use protected_profile::ProtectedProfileApply;
pub use service::{InstallOptions, Service, ServiceConfig, ServiceStatus};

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

    #[error("Operation cancelled")]
    Cancelled,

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

#[derive(Debug)]
pub struct CoreSnapshot {
    pub core: CoreStatus,
    /// Only a Service status query includes unit details. Control actions return the Core state.
    pub service: Option<ServiceStatus>,
}

impl fmt::Display for CoreSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(service) = &self.service {
            writeln!(f, "{service}")?;
        }
        write!(f, "Mihomo: {}", self.core)
    }
}

impl From<CoreStatus> for CoreSnapshot {
    fn from(core: CoreStatus) -> Self {
        Self { core, service: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoreAction {
    Status,
    Start,
    Stop,
    Restart,
}

#[async_trait]
pub trait ProfileApplier: Send + Sync {
    /// Writes the Profile and reloads a running Core. A reload that fails after the file was
    /// written is an error too: the Core keeps running with the previous configuration until
    /// it is restarted.
    async fn apply(&self, request: ApplyProfile) -> Result<(), BackendError>;
}

/// Core management is synchronous. Tokio callers should use `spawn_blocking`
/// so the Linux service can wait for D-Bus on the current runtime.
pub trait CoreBackend: ProfileApplier {
    /// Only a Service status query includes unit details in the snapshot.
    fn run(&self, action: CoreAction) -> Result<CoreSnapshot, BackendError>;
}

pub trait DirectBackend: CoreBackend {
    fn new(config: DirectConfig, api: MihomoApiConfig) -> Self;
    fn trust(&self, identity: BinaryIdentity) -> Result<(), BackendError>;
}

pub trait ServiceBackend: CoreBackend {
    fn new(config: ServiceConfig, api: MihomoApiConfig) -> Self;
    fn inspect_service(&self) -> Result<ServiceStatus, BackendError>;
    fn install(&self, options: InstallOptions) -> Result<ServiceStatus, BackendError>;
    fn uninstall(&self) -> Result<(), BackendError>;
}

pub enum CoreManager {
    Direct(Direct),
    Service(Service),
}

impl CoreManager {
    pub fn new(config: &Config) -> Option<Self> {
        let manage = config.manage.as_ref()?;
        let api = MihomoApiConfig::from(config);
        Some(match manage {
            ManageConfig::Direct(direct) => Self::Direct(DirectBackend::new(direct.clone(), api)),
            ManageConfig::Service(service) => {
                Self::Service(ServiceBackend::new(service.clone(), api))
            }
        })
    }

    pub fn service(&self) -> Option<&Service> {
        match self {
            Self::Direct(_) => None,
            Self::Service(backend) => Some(backend),
        }
    }

    pub fn into_applier(self) -> Arc<dyn ProfileApplier> {
        match self {
            Self::Direct(backend) => Arc::new(backend),
            Self::Service(backend) => Arc::new(backend),
        }
    }

    pub fn run(&self, action: CoreAction) -> Result<CoreSnapshot, BackendError> {
        match self {
            Self::Direct(backend) => backend.run(action),
            Self::Service(backend) => backend.run(action),
        }
    }

    pub fn trust(&self, identity: BinaryIdentity) -> Result<(), BackendError> {
        match self {
            Self::Direct(backend) => backend.trust(identity),
            Self::Service(_) => Err(BackendError::Unsupported(
                "The Service backend starts Mihomo through systemd and does not confirm executables",
            )),
        }
    }
}
