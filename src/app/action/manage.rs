use super::Action;

#[derive(Debug, Clone)]
pub enum ManageAction {
    #[cfg(target_os = "linux")]
    ApplyProtectedProfile(crate::mihomo::ProtectedProfileApply),
}

impl From<ManageAction> for Action {
    fn from(action: ManageAction) -> Self {
        Self::Manage(action)
    }
}
