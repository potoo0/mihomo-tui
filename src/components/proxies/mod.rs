mod groups;
mod providers;
mod settings;

use anyhow::Result;
use crossterm::event::{KeyEvent, MouseEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use strum::VariantArray;
use throbber_widgets_tui::ThrobberState;

use self::groups::ProxyGroupsComponent;
pub(super) use self::groups::{ProxyDetailComponent, ProxyInspectComponent};
pub(super) use self::providers::ProxyProviderDetailComponent;
use self::providers::ProxyProvidersComponent;
pub(super) use self::settings::ProxySettingComponent;
use crate::app::action::Action;
use crate::components::sub_tab::{SubTab, SubTabHost};
use crate::components::{
    Component, ComponentContext, ComponentId, ComponentIdentity, SubTabComponent,
};
use crate::store::hub::StoreLifecycle;
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::status::{Status, StatusLine};
use crate::ui::symbols::arrow;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, VariantArray)]
enum ProxySubTab {
    #[default]
    Groups,
    Providers,
}

// Retain only the selected subtab when the page is recycled.
impl StoreLifecycle for ProxySubTab {}

impl SubTab for ProxySubTab {
    fn index(self) -> usize {
        self as usize
    }

    fn title_key(self) -> &'static str {
        match self {
            Self::Groups => "tabs.proxies",
            Self::Providers => "tabs.proxy_providers",
        }
    }

    fn create(self, ctx: &ComponentContext) -> Result<Box<dyn SubTabComponent>> {
        let component: Box<dyn SubTabComponent> = match self {
            Self::Groups => Box::new(ProxyGroupsComponent::new(ctx)?),
            Self::Providers => Box::new(ProxyProvidersComponent::new(ctx)?),
        };
        Ok(component)
    }
}

pub struct ProxiesComponent {
    host: SubTabHost<ProxySubTab>,
}

impl ProxiesComponent {
    pub fn new(ctx: &ComponentContext) -> Result<Self> {
        Ok(Self { host: SubTabHost::new(ctx)? })
    }
}

impl ComponentIdentity for ProxiesComponent {
    fn id(&self) -> ComponentId {
        ComponentId::Proxies
    }
}

impl Component for ProxiesComponent {
    fn start(&mut self) -> Result<()> {
        self.host.start()
    }

    fn shortcuts(&self) -> Vec<Shortcut> {
        self.host.shortcuts()
    }

    fn handle_key_event(&mut self, key: KeyEvent) -> Result<Option<Action>> {
        self.host.handle_key_event(key)
    }

    fn handle_mouse_event(&mut self, mouse: MouseEvent) -> Result<Option<Action>> {
        self.host.handle_mouse_event(mouse)
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::TabSwitch(tab) if tab == self.id() => self.host.activate_selected(),
            Action::TabSwitch(_) => Ok(None),
            Action::ProxySettingChanged => {
                self.host.broadcast(action)?;
                Ok(None)
            }
            _ => self.host.update(action),
        }
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        self.host.draw(frame, area)
    }
}

fn navigation_shortcut() -> Shortcut {
    Shortcut::new(vec![
        Fragment::key(arrow::LEFT),
        Fragment::sep("/"),
        Fragment::key(arrow::UP),
        Fragment::sep("/"),
        Fragment::key("PgUp"),
        Fragment::sep("/"),
        Fragment::key("g"),
        Fragment::label("shortcuts.nav"),
        Fragment::key("G"),
        Fragment::sep("/"),
        Fragment::key("PgDn"),
        Fragment::sep("/"),
        Fragment::key(arrow::DOWN),
        Fragment::sep("/"),
        Fragment::key(arrow::RIGHT),
    ])
}

fn render_status(
    frame: &mut Frame,
    area: Rect,
    loading: Option<&ThrobberState>,
    testing: Option<&ThrobberState>,
) {
    let statuses = [
        testing.map(|state| (Status::Testing, Some(state))),
        loading.map(|state| (Status::Loading, Some(state))),
    ];
    frame.render_widget(StatusLine::from(statuses), area);
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use tokio::sync::mpsc::unbounded_channel;

    use super::*;
    use crate::store::proxy::{Proxies, ProxyProviders};

    #[tokio::test]
    async fn lazy_subtabs_keep_components_and_selection_until_page_recycling() {
        let (actions, _rx) = unbounded_channel();
        let ctx = ComponentContext { actions, ..ComponentContext::test_ctx() };
        let mut page = ProxiesComponent::new(&ctx).unwrap();
        assert!(ctx.stores.get::<Proxies>().is_err());
        assert!(ctx.stores.get::<ProxyProviders>().is_err());
        page.start().unwrap();
        assert!(ctx.stores.get::<Proxies>().is_ok());
        assert!(ctx.stores.get::<ProxyProviders>().is_err());
        let groups = page
            .host
            .get(ProxySubTab::Groups)
            .map(|component| component as *const dyn SubTabComponent as *const u8);

        page.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        assert_eq!(page.host.selected(), ProxySubTab::Providers);
        assert!(ctx.stores.get::<ProxyProviders>().is_ok());
        page.update(Action::TabSwitch(ComponentId::Proxies)).unwrap();
        assert_eq!(page.host.selected(), ProxySubTab::Providers);
        page.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        assert_eq!(
            groups,
            page.host
                .get(ProxySubTab::Groups)
                .map(|component| component as *const dyn SubTabComponent as *const u8)
        );
        page.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        drop(page);
        ctx.stores.release_unused(|_| false);
        assert!(ctx.stores.get::<Proxies>().is_err());
        assert!(ctx.stores.get::<ProxyProviders>().is_err());

        let mut page = ProxiesComponent::new(&ctx).unwrap();
        assert_eq!(page.host.selected(), ProxySubTab::Providers);
        page.start().unwrap();
        assert!(page.host.get(ProxySubTab::Groups).is_none());
        assert!(page.host.get(ProxySubTab::Providers).is_some());
    }
}
