use super::DirectConfig;
use crate::mihomo::{
    BackendError, BinaryIdentity, CoreAction, CoreBackend, CoreStatus, DirectBackend,
};

const UNAVAILABLE: &str = "Direct Mihomo management is not implemented on this platform";

pub struct Direct;

impl DirectBackend for Direct {
    fn new(_: DirectConfig) -> Self {
        Self
    }

    fn trust(&self, _: BinaryIdentity) -> Result<(), BackendError> {
        Err(BackendError::Unsupported(UNAVAILABLE))
    }
}

impl CoreBackend for Direct {
    fn run(&self, _: CoreAction) -> Result<CoreStatus, BackendError> {
        Err(BackendError::Unsupported(UNAVAILABLE))
    }
}
