mod list;
mod providers;

use anyhow::Result;
use crossterm::event::{KeyEvent, MouseEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use strum::VariantArray;

use self::list::RuleListComponent;
use self::providers::RuleProvidersComponent;
use crate::app::action::Action;
use crate::components::sub_tab::{SubTab, SubTabHost};
use crate::components::{
    Component, ComponentContext, ComponentId, ComponentIdentity, SubTabComponent,
};
use crate::store::hub::StoreLifecycle;
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::symbols::arrow;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, VariantArray)]
enum RuleSubTab {
    #[default]
    List,
    Providers,
}

// Retain only the selected subtab when the page is recycled.
impl StoreLifecycle for RuleSubTab {}

impl SubTab for RuleSubTab {
    fn index(self) -> usize {
        self as usize
    }

    fn title_key(self) -> &'static str {
        match self {
            Self::List => "tabs.rules",
            Self::Providers => "tabs.rule_providers",
        }
    }

    fn create(self, ctx: &ComponentContext) -> Result<Box<dyn SubTabComponent>> {
        let component: Box<dyn SubTabComponent> = match self {
            Self::List => Box::new(RuleListComponent::new(ctx)),
            Self::Providers => Box::new(RuleProvidersComponent::new(ctx)),
        };
        Ok(component)
    }
}

pub struct RulesComponent {
    host: SubTabHost<RuleSubTab>,
}

impl RulesComponent {
    pub fn new(ctx: &ComponentContext) -> Result<Self> {
        Ok(Self { host: SubTabHost::new(ctx)? })
    }
}

impl ComponentIdentity for RulesComponent {
    fn id(&self) -> ComponentId {
        ComponentId::Rules
    }
}

impl Component for RulesComponent {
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
            _ => self.host.update(action),
        }
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        self.host.draw(frame, area)
    }
}

fn navigation_shortcut() -> Shortcut {
    Shortcut::new(vec![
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
    ])
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use tokio::sync::mpsc::unbounded_channel;

    use super::*;

    fn take_filter(action: Option<Action>) -> Option<String> {
        match action {
            Some(Action::FilterSet(pattern)) => pattern,
            other => panic!("expected filter restoration, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn filters_are_independent_and_subtabs_are_created_once() {
        let (actions, _rx) = unbounded_channel();
        let ctx = ComponentContext { actions, ..ComponentContext::test_ctx() };
        let mut page = RulesComponent::new(&ctx).unwrap();
        assert!(page.host.get(RuleSubTab::List).is_none());
        assert!(page.host.get(RuleSubTab::Providers).is_none());
        page.start().unwrap();
        assert!(page.host.get(RuleSubTab::List).is_some());
        assert!(page.host.get(RuleSubTab::Providers).is_none());
        page.update(Action::FilterChanged(Some("DOMAIN".into()))).unwrap();
        let list = page
            .host
            .get(RuleSubTab::List)
            .map(|component| component as *const dyn SubTabComponent as *const u8);

        let restored =
            page.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        assert_eq!(take_filter(restored), None);
        assert_eq!(page.host.selected(), RuleSubTab::Providers);
        page.update(Action::FilterChanged(Some("source".into()))).unwrap();
        let providers = page
            .host
            .get(RuleSubTab::Providers)
            .map(|component| component as *const dyn SubTabComponent as *const u8);

        let restored = page.update(Action::TabSwitch(ComponentId::Rules)).unwrap();
        assert_eq!(take_filter(restored).as_deref(), Some("source"));
        assert_eq!(page.host.selected(), RuleSubTab::Providers);
        let restored =
            page.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        assert_eq!(take_filter(restored).as_deref(), Some("DOMAIN"));
        assert_eq!(
            list,
            page.host
                .get(RuleSubTab::List)
                .map(|component| component as *const dyn SubTabComponent as *const u8)
        );
        page.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        assert_eq!(
            providers,
            page.host
                .get(RuleSubTab::Providers)
                .map(|component| component as *const dyn SubTabComponent as *const u8)
        );
    }

    #[tokio::test]
    async fn recycling_retains_only_subtab_selection() {
        let (actions, _rx) = unbounded_channel();
        let ctx = ComponentContext { actions, ..ComponentContext::test_ctx() };
        let mut page = RulesComponent::new(&ctx).unwrap();
        page.start().unwrap();
        page.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        assert!(page.host.get(RuleSubTab::List).is_some());
        page.update(Action::FilterChanged(Some("source".into()))).unwrap();
        drop(page);
        ctx.stores.release_unused(|_| false);

        let mut page = RulesComponent::new(&ctx).unwrap();
        assert_eq!(page.host.selected(), RuleSubTab::Providers);
        assert!(page.host.get(RuleSubTab::List).is_none());
        assert!(page.host.get(RuleSubTab::Providers).is_none());
        let restored = page.update(Action::TabSwitch(ComponentId::Rules)).unwrap();
        assert_eq!(take_filter(restored), None);
        assert!(page.host.get(RuleSubTab::List).is_none());
    }
}
