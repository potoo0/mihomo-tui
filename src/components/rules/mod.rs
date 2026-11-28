mod list;
mod providers;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType};
use strum::{EnumIter, IntoEnumIterator};
use throbber_widgets_tui::{BRAILLE_SIX, Throbber, ThrobberState, WhichUse};

use self::list::RuleListComponent;
use self::providers::RuleProvidersComponent;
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
enum RuleSubTab {
    #[default]
    List,
    Providers,
}

impl RuleSubTab {
    fn title_key(self) -> &'static str {
        match self {
            Self::List => "tabs.rules",
            Self::Providers => "tabs.rule_providers",
        }
    }
}

// Retain only the selected subtab when the page is recycled.
impl StoreLifecycle for RuleSubTab {}

pub struct RulesComponent {
    ctx: ComponentContext,
    sub_tab: StoreRef<RuleSubTab>,
    list: Option<RuleListComponent>,
    providers: Option<RuleProvidersComponent>,
}

impl RulesComponent {
    pub fn new(ctx: &ComponentContext) -> Result<Self> {
        let sub_tab = ctx.stores.get_or_register(|| Ok(RuleSubTab::default()))?;
        Ok(Self { ctx: ctx.clone(), sub_tab, list: None, providers: None })
    }

    fn selected(&self) -> RuleSubTab {
        self.sub_tab.snapshot()
    }

    fn ensure_sub_tab(&mut self, sub_tab: RuleSubTab) -> Result<()> {
        match sub_tab {
            RuleSubTab::List if self.list.is_none() => {
                let mut component = RuleListComponent::new(&self.ctx);
                component.start()?;
                self.list = Some(component);
            }
            RuleSubTab::Providers if self.providers.is_none() => {
                let mut component = RuleProvidersComponent::new(&self.ctx);
                component.start()?;
                self.providers = Some(component);
            }
            _ => {}
        }
        Ok(())
    }

    active_sub_tab! {
        RuleSubTab::List => list,
        RuleSubTab::Providers => providers,
    }

    fn activate(&mut self, sub_tab: RuleSubTab) -> Result<Option<Action>> {
        self.ensure_sub_tab(sub_tab)?;
        self.sub_tab.update(|selected| *selected = sub_tab);
        self.active_mut().activate()
    }

    fn switch_sub_tab(&mut self) -> Result<Option<Action>> {
        let next = match self.selected() {
            RuleSubTab::List => RuleSubTab::Providers,
            RuleSubTab::Providers => RuleSubTab::List,
        };
        let action = self.activate(next)?;
        self.ctx.actions.send(Action::Shortcuts(self.shortcuts()))?;
        Ok(action)
    }
}

impl ComponentIdentity for RulesComponent {
    fn id(&self) -> ComponentId {
        ComponentId::Rules
    }
}

impl Component for RulesComponent {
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
            Action::Tick | Action::LanguageChanged(_) | Action::Quit => {
                if let Some(component) = &mut self.list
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

fn sub_tab_block(active: RuleSubTab, focused: Option<usize>, count: usize) -> Block<'static> {
    let mut spans = Vec::with_capacity(10);
    spans.push(Span::raw(TOP_TITLE_LEFT));
    for (index, tab) in RuleSubTab::iter().enumerate() {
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
                Span::styled(
                    focused.map(|index| (index + 1).to_string()).unwrap_or_else(|| "-".into()),
                    Color::LightCyan,
                ),
                Span::raw("/"),
                Span::styled(count.to_string(), Color::Cyan),
                Span::raw(")"),
            ]);
        }
    }
    spans.push(Span::raw(TOP_TITLE_RIGHT));
    Block::bordered().border_type(BorderType::Rounded).title(Line::from(spans))
}

fn render_status(frame: &mut Frame, area: Rect, label: &str, state: &mut ThrobberState) {
    let symbol = Throbber::default()
        .label(rust_i18n::t!(label))
        .style(Style::default().fg(Color::White).bg(Color::Green).bold())
        .throbber_style(Style::default().fg(Color::White).bg(Color::Green).bold())
        .throbber_set(BRAILLE_SIX)
        .use_type(WhichUse::Spin);
    frame.render_stateful_widget(
        symbol,
        Rect::new(area.right().saturating_sub(11), area.y, 10, 1),
        state,
    );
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
        assert!(page.list.is_none());
        assert!(page.providers.is_none());
        page.start().unwrap();
        assert!(page.list.is_some());
        assert!(page.providers.is_none());
        page.update(Action::FilterChanged(Some("DOMAIN".into()))).unwrap();
        let list = std::ptr::from_ref(page.list.as_ref().unwrap());

        let restored =
            page.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        assert_eq!(take_filter(restored), None);
        assert_eq!(page.selected(), RuleSubTab::Providers);
        page.update(Action::FilterChanged(Some("source".into()))).unwrap();
        let providers = std::ptr::from_ref(page.providers.as_ref().unwrap());

        let restored = page.update(Action::TabSwitch(ComponentId::Rules)).unwrap();
        assert_eq!(take_filter(restored).as_deref(), Some("source"));
        assert_eq!(page.selected(), RuleSubTab::Providers);
        let restored =
            page.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        assert_eq!(take_filter(restored).as_deref(), Some("DOMAIN"));
        assert_eq!(list, std::ptr::from_ref(page.list.as_ref().unwrap()));
        page.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        assert_eq!(providers, std::ptr::from_ref(page.providers.as_ref().unwrap()));
    }

    #[tokio::test]
    async fn recycling_retains_only_subtab_selection() {
        let (actions, _rx) = unbounded_channel();
        let ctx = ComponentContext { actions, ..ComponentContext::test_ctx() };
        let mut page = RulesComponent::new(&ctx).unwrap();
        page.start().unwrap();
        page.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        assert!(page.list.is_some());
        page.update(Action::FilterChanged(Some("source".into()))).unwrap();
        drop(page);
        ctx.stores.release_unused(|_| false);

        let mut page = RulesComponent::new(&ctx).unwrap();
        assert_eq!(page.selected(), RuleSubTab::Providers);
        assert!(page.list.is_none());
        assert!(page.providers.is_none());
        let restored = page.update(Action::TabSwitch(ComponentId::Rules)).unwrap();
        assert_eq!(take_filter(restored), None);
        assert!(page.list.is_none());
    }
}
