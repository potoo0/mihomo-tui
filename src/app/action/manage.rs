use std::fmt;
use std::sync::Arc;

use anyhow::Context;
use tokio::sync::mpsc;

use super::Action;
use crate::mihomo::{BackendError, BinaryIdentity, CoreAction, CoreManager, CoreSnapshot};
use crate::store::manage::profile::ProfileEntry;

pub type OperationResult = Result<Option<CoreSnapshot>, BackendError>;

#[derive(Clone)]
pub struct CoreOperation {
    pub manager: Arc<CoreManager>,
    pub action: CoreAction,
    pub result: mpsc::Sender<OperationResult>,
}

impl CoreOperation {
    pub fn new(
        manager: Arc<CoreManager>,
        action: CoreAction,
    ) -> (Self, mpsc::Receiver<OperationResult>) {
        let (result, receiver) = mpsc::channel(1);
        (Self { manager, action, result }, receiver)
    }

    pub async fn run(
        &self,
        approval: Option<BinaryIdentity>,
    ) -> Result<CoreSnapshot, BackendError> {
        let manager = Arc::clone(&self.manager);
        let action = self.action;
        tokio::task::spawn_blocking(move || {
            if let Some(identity) = approval {
                manager.trust(identity)?;
            }
            manager.run(action)
        })
        .await
        .context("Mihomo operation was interrupted")?
    }
}

impl fmt::Debug for CoreOperation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoreOperation").field("action", &self.action).finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub enum ManageAction {
    RunService(CoreOperation),
    #[cfg(target_os = "linux")]
    ApplyProtectedProfile(crate::mihomo::ProtectedProfileApply),
    ProfileFormRequest(Option<Arc<ProfileEntry>>),
    ProfileOverridesRequest(Arc<ProfileEntry>),
    ProfileViewRequest(Arc<ProfileEntry>),
    ProfileSaved(String),
    /// A Profile Apply wrote the configuration file; views showing it recompute their state.
    ProfileApplied,
    OverrideFormRequest(Option<String>),
    OverrideSaved(String),
}

impl From<ManageAction> for Action {
    fn from(action: ManageAction) -> Self {
        Self::Manage(action)
    }
}
