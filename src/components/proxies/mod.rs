mod groups;
mod providers;
mod settings;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType};
use strum::{EnumIter, IntoEnumIterator};
use throbber_widgets_tui::{BLACK_CIRCLE, BRAILLE_SIX, Throbber, ThrobberState, WhichUse};

use self::groups::ProxyGroupsComponent;
pub(super) use self::groups::{ProxyDetailComponent, ProxyInspectComponent};
pub(super) use self::providers::ProxyProviderDetailComponent;
use self::providers::ProxyProvidersComponent;
pub(super) use self::settings::ProxySettingComponent;
use crate::app::action::Action;
use crate::components::sub_tab::active_sub_tab;
use crate::components::{
    Component, ComponentContext, ComponentId, ComponentIdentity, SubTabComponent,
};
use crate::store::hub::{StoreLifecycle, StoreRef};
use crate::ui::layout::{TOP_TITLE_LEFT, TOP_TITLE_RIGHT};
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::symbols::{arrow, key};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, EnumIter)]
enum ProxySubTab {
    #[default]
    Groups,
    Providers,
}

impl ProxySubTab {
    fn title_key(self) -> &'static str {
        match self {
            Self::Groups => "tabs.proxies",
            Self::Providers => "tabs.proxy_providers",
        }
    }
}

// Retain only the selected subtab when the page is recycled.
impl StoreLifecycle for ProxySubTab {}

pub struct ProxiesComponent {
    ctx: ComponentContext,
    sub_tab: StoreRef<ProxySubTab>,
    groups: Option<ProxyGroupsComponent>,
    providers: Option<ProxyProvidersComponent>,
}

impl ProxiesComponent {
    pub fn new(ctx: &ComponentContext) -> Result<Self> {
        let sub_tab = ctx.stores.get_or_register(|| Ok(ProxySubTab::default()))?;
        Ok(Self { ctx: ctx.clone(), sub_tab, groups: None, providers: None })
    }

    fn selected(&self) -> ProxySubTab {
        self.sub_tab.snapshot()
    }

    fn ensure_sub_tab(&mut self, sub_tab: ProxySubTab) -> Result<()> {
        match sub_tab {
            ProxySubTab::Groups if self.groups.is_none() => {
                let mut component = ProxyGroupsComponent::new(&self.ctx)?;
                component.start()?;
                self.groups = Some(component);
            }
            ProxySubTab::Providers if self.providers.is_none() => {
                let mut component = ProxyProvidersComponent::new(&self.ctx)?;
                component.start()?;
                self.providers = Some(component);
            }
            _ => {}
        }
        Ok(())
    }

    active_sub_tab! {
        ProxySubTab::Groups => groups,
        ProxySubTab::Providers => providers,
    }

    fn activate(&mut self, sub_tab: ProxySubTab) -> Result<Option<Action>> {
        self.ensure_sub_tab(sub_tab)?;
        self.sub_tab.update(|selected| *selected = sub_tab);
        self.active_mut().activate()
    }

    fn switch_sub_tab(&mut self) -> Result<Option<Action>> {
        let next = match self.selected() {
            ProxySubTab::Groups => ProxySubTab::Providers,
            ProxySubTab::Providers => ProxySubTab::Groups,
        };
        let action = self.activate(next)?;
        self.ctx.actions.send(Action::Shortcuts(self.shortcuts()))?;
        Ok(action)
    }
}

impl ComponentIdentity for ProxiesComponent {
    fn id(&self) -> ComponentId {
        ComponentId::Proxies
    }
}

impl Component for ProxiesComponent {
    fn start(&mut self) -> Result<()> {
        self.ensure_sub_tab(self.selected())
    }

    fn shortcuts(&self) -> Vec<Shortcut> {
        let mut shortcuts = vec![Shortcut::new(vec![
            Fragment::key(key::SHIFT_TAB),
            Fragment::label("shortcuts.tab").compact_sep("/"),
            Fragment::key(key::TAB),
        ])];
        shortcuts.extend(self.active().shortcuts());
        shortcuts
    }

    fn handle_key_event(&mut self, key: KeyEvent) -> Result<Option<Action>> {
        match (key.code, key.modifiers) {
            (KeyCode::Tab, KeyModifiers::NONE)
            | (KeyCode::BackTab, KeyModifiers::SHIFT | KeyModifiers::NONE) => self.switch_sub_tab(),
            _ => self.active_mut().handle_key_event(key),
        }
    }

    fn handle_mouse_event(&mut self, mouse: MouseEvent) -> Result<Option<Action>> {
        self.active_mut().handle_mouse_event(mouse)
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::TabSwitch(tab) if tab == self.id() => self.activate(self.selected()),
            Action::TabSwitch(_) => Ok(None),
            Action::Tick
            | Action::LanguageChanged(_)
            | Action::ProxySettingChanged
            | Action::Quit => {
                if let Some(component) = &mut self.groups
                    && let Some(next) = component.update(action.clone())?
                {
                    self.ctx.actions.send(next)?;
                }
                if let Some(component) = &mut self.providers
                    && let Some(next) = component.update(action)?
                {
                    self.ctx.actions.send(next)?;
                }
                Ok(None)
            }
            _ => self.active_mut().update(action),
        }
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        self.active_mut().draw(frame, area)
    }
}

fn sub_tab_block(active: ProxySubTab, count: usize) -> Block<'static> {
    let mut spans = Vec::with_capacity(8);
    spans.push(Span::raw(TOP_TITLE_LEFT));
    for (index, tab) in ProxySubTab::iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(" │ ", Color::DarkGray));
        }
        let style = if tab == active {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default().fg(Color::Reset)
        };
        spans.push(Span::styled(rust_i18n::t!(tab.title_key()).into_owned(), style));
        if tab == active {
            spans.extend([
                Span::raw(" ("),
                Span::styled(count.to_string(), Color::LightCyan),
                Span::raw(")"),
            ]);
        }
    }
    spans.push(Span::raw(TOP_TITLE_RIGHT));
    Block::bordered().border_type(BorderType::Rounded).title(Line::from(spans))
}

fn render_status(
    frame: &mut Frame,
    area: Rect,
    loading: Option<&mut ThrobberState>,
    testing: Option<&mut ThrobberState>,
) {
    if let Some(state) = testing {
        let symbol = Throbber::default()
            .label(rust_i18n::t!("status.testing"))
            .style(Style::default().fg(Color::White).bg(Color::Green).bold())
            .throbber_style(Style::default().fg(Color::White).bg(Color::Green).bold())
            .throbber_set(BLACK_CIRCLE)
            .use_type(WhichUse::Spin);
        frame.render_stateful_widget(
            symbol,
            Rect::new(area.right().saturating_sub(20), area.y, 9, 1),
            state,
        );
    }
    if let Some(state) = loading {
        let symbol = Throbber::default()
            .label(rust_i18n::t!("status.loading"))
            .style(Style::default().fg(Color::White).bg(Color::Green).bold())
            .throbber_style(Style::default().fg(Color::White).bg(Color::Green).bold())
            .throbber_set(BRAILLE_SIX)
            .use_type(WhichUse::Spin);
        frame.render_stateful_widget(
            symbol,
            Rect::new(area.right().saturating_sub(10), area.y, 9, 1),
            state,
        );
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

#[cfg(test)]
mod tests {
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
        let groups = std::ptr::from_ref(page.groups.as_ref().unwrap());

        page.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        assert_eq!(page.selected(), ProxySubTab::Providers);
        assert!(ctx.stores.get::<ProxyProviders>().is_ok());
        page.update(Action::TabSwitch(ComponentId::Proxies)).unwrap();
        assert_eq!(page.selected(), ProxySubTab::Providers);
        page.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        assert_eq!(groups, std::ptr::from_ref(page.groups.as_ref().unwrap()));
        page.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        drop(page);
        ctx.stores.release_unused(|_| false);
        assert!(ctx.stores.get::<Proxies>().is_err());
        assert!(ctx.stores.get::<ProxyProviders>().is_err());

        let mut page = ProxiesComponent::new(&ctx).unwrap();
        assert_eq!(page.selected(), ProxySubTab::Providers);
        page.start().unwrap();
        assert!(page.groups.is_none());
        assert!(page.providers.is_some());
    }
}
