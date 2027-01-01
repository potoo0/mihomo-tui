use async_trait::async_trait;

use super::{InstallOptions, ServiceConfig, ServiceStatus};
use crate::config::MihomoApiConfig;
use crate::mihomo::{
    ApplyProfile, BackendError, CoreAction, CoreBackend, CoreSnapshot, ProfileApplier,
    ServiceBackend,
};
use crate::utils::signal::SigintGuard;

const UNAVAILABLE: &str = "System service management is not implemented on this platform";

pub struct Service;

impl ServiceBackend for Service {
    fn new(_: ServiceConfig, _: MihomoApiConfig) -> Self {
        Self
    }

    fn inspect_service(&self) -> Result<ServiceStatus, BackendError> {
        Err(BackendError::Unsupported(UNAVAILABLE))
    }

    fn install(&self, _: InstallOptions) -> Result<ServiceStatus, BackendError> {
        Err(BackendError::Unsupported(UNAVAILABLE))
    }

    fn uninstall(&self, _: &SigintGuard) -> Result<(), BackendError> {
        Err(BackendError::Unsupported(UNAVAILABLE))
    }
}

impl CoreBackend for Service {
    fn run(&self, _: CoreAction) -> Result<CoreSnapshot, BackendError> {
        Err(BackendError::Unsupported(UNAVAILABLE))
    }
}

#[async_trait]
impl ProfileApplier for Service {
    async fn apply(&self, _: ApplyProfile) -> Result<(), BackendError> {
        Err(BackendError::Unsupported("Profile Apply is not implemented for this backend"))
    }
}
