use strum::IntoStaticStr;

use super::overrides::OverrideFormComponent;
use super::profile::{ProfileFormComponent, ProfileOverridesComponent, ProfileViewComponent};
use crate::app::action::ManageAction;
use crate::components::{ComponentContext, PopupComponent};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr)]
#[cfg_attr(test, derive(Default, strum::EnumIter))]
pub enum ManagePopupId {
    // PopupId::iter() needs a default value for its nested variant.
    #[cfg_attr(test, default)]
    ProfileForm,
    ProfileOverrides,
    ProfileView,
    OverrideForm,
}

impl ManagePopupId {
    pub fn from_action(action: &ManageAction) -> Option<Self> {
        match action {
            ManageAction::ProfileFormRequest(_) => Some(Self::ProfileForm),
            ManageAction::ProfileOverridesRequest(_) => Some(Self::ProfileOverrides),
            ManageAction::ProfileViewRequest(_) => Some(Self::ProfileView),
            ManageAction::OverrideFormRequest(_) => Some(Self::OverrideForm),
            _ => None,
        }
    }

    pub fn create(self, ctx: &ComponentContext) -> Box<dyn PopupComponent> {
        match self {
            Self::ProfileForm => Box::new(ProfileFormComponent::new(ctx)),
            Self::ProfileOverrides => Box::new(ProfileOverridesComponent::new(ctx)),
            Self::ProfileView => Box::new(ProfileViewComponent::new(ctx)),
            Self::OverrideForm => Box::new(OverrideFormComponent::new(ctx)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::components::{ComponentId, PopupId};
    use crate::store::manage::profile::{ProfileEntry, ProfileMetadata, ProfileSource};

    #[test]
    fn popup_requests_preserve_component_names() {
        let profile = Arc::new(ProfileEntry {
            id: "example".into(),
            directory: "profiles/example".into(),
            metadata: ProfileMetadata {
                name: "Example".into(),
                source: ProfileSource::File { path: "config.yaml".into() },
                overrides: Vec::new(),
            },
            has_snapshot: false,
        });
        for (action, name) in [
            (ManageAction::ProfileFormRequest(None), "ProfileForm"),
            (ManageAction::ProfileOverridesRequest(profile.clone()), "ProfileOverrides"),
            (ManageAction::ProfileViewRequest(profile), "ProfileView"),
            (ManageAction::OverrideFormRequest(None), "OverrideForm"),
        ] {
            let id = ManagePopupId::from_action(&action).unwrap();
            assert_eq!(ComponentId::Popup(PopupId::Manage(id)).full_name(), name);
        }
        assert!(
            ManagePopupId::from_action(&ManageAction::ProfileSaved("example".into())).is_none()
        );
    }
}
