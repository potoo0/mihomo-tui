use strum::IntoStaticStr;

use super::profile::ProfileFormComponent;
use crate::app::action::ManageAction;
use crate::components::{ComponentContext, PopupComponent};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr)]
#[cfg_attr(test, derive(Default, strum::EnumIter))]
pub enum ManagePopupId {
    // PopupId::iter() needs a default value for its nested variant.
    #[cfg_attr(test, default)]
    ProfileForm,
}

impl ManagePopupId {
    pub fn from_action(action: &ManageAction) -> Option<Self> {
        match action {
            ManageAction::ProfileFormRequest(_) => Some(Self::ProfileForm),
            _ => None,
        }
    }

    pub fn create(self, ctx: &ComponentContext) -> Box<dyn PopupComponent> {
        match self {
            Self::ProfileForm => Box::new(ProfileFormComponent::new(ctx)),
        }
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::components::{ComponentId, PopupId};

    #[test]
    fn popup_requests_preserve_component_names() {
        for (action, name) in [(ManageAction::ProfileFormRequest(None), "ProfileForm")] {
            let id = ManagePopupId::from_action(&action).unwrap();
            assert_eq!(ComponentId::Popup(PopupId::Manage(id)).full_name(), name);
        }
        assert!(
            ManagePopupId::from_action(&ManageAction::ProfileSaved("example".into())).is_none()
        );
    }
}
