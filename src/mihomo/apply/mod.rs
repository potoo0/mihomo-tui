use std::sync::Arc;

use strum::VariantArray;
use tokio::sync::mpsc::UnboundedSender;

use super::{BackendError, BinaryIdentity};
use crate::app::action::Action;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(all(test, target_os = "linux"))]
mod tests;

#[cfg(target_os = "linux")]
pub(super) use linux::{ApplyTarget, validate};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, VariantArray)]
pub enum ApplyStep {
    Validate,
    Write,
    Reload,
}

pub enum ApplyEvent {
    Started(ApplyStep),
    Finished(Result<(), BackendError>),
    Cancelled,
}

pub struct ApplyProfile {
    pub yaml: Arc<str>,
    pub progress: UnboundedSender<ApplyEvent>,
    pub actions: UnboundedSender<Action>,
    pub approval: Option<BinaryIdentity>,
}
