use async_trait::async_trait;

use super::{DirectConfig, DirectPaths};
use crate::config::MihomoApiConfig;
use crate::mihomo::{
    ApplyProfile, BackendError, BinaryIdentity, CoreAction, CoreBackend, CoreSnapshot,
    DirectBackend, ProfileApplier,
};

const UNAVAILABLE: &str = "Direct Mihomo management is not implemented on this platform";

pub struct Direct;

impl Direct {
    pub fn stop_for_uninstall(&self) -> anyhow::Result<()> {
        Err(BackendError::Unsupported(UNAVAILABLE).into())
    }
}

impl DirectPaths {
    pub fn for_current_user() -> Option<Self> {
        None
    }
}

impl DirectBackend for Direct {
    fn new(_: DirectConfig, _: MihomoApiConfig) -> Self {
        Self
    }

    fn trust(&self, _: BinaryIdentity) -> Result<(), BackendError> {
        Err(BackendError::Unsupported(UNAVAILABLE))
    }
}

impl CoreBackend for Direct {
    fn run(&self, _: CoreAction) -> Result<CoreSnapshot, BackendError> {
        Err(BackendError::Unsupported(UNAVAILABLE))
    }
}

#[async_trait]
impl ProfileApplier for Direct {
    async fn apply(&self, _: ApplyProfile) -> Result<(), BackendError> {
        Err(BackendError::Unsupported("Profile Apply is not implemented for this backend"))
    }
}
