use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType};
use strum::VariantArray;

use crate::app::action::Action;
use crate::components::ComponentContext;
use crate::store::hub::{StoreLifecycle, StoreRef};
use crate::ui::layout::{TOP_TITLE_LEFT, TOP_TITLE_RIGHT};
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::symbols::key;

/// A page-owned subtab, with no global component identity or root registration.
pub trait SubTabComponent {
    fn shortcuts(&self) -> Vec<Shortcut> {
        vec![]
    }

    fn status_title(&self) -> Option<Line<'static>> {
        None
    }

    /// Start loading once, when the parent first creates this subtab.
    fn start(&mut self) -> Result<()> {
        Ok(())
    }

    /// Restore shared UI state whenever this subtab becomes visible.
    fn activate(&mut self) -> Result<Option<Action>> {
        Ok(None)
    }

    /// Stop background work while another subtab is visible.
    fn deactivate(&mut self) {}

    fn handle_key_event(&mut self, _key: KeyEvent) -> Result<Option<Action>> {
        Ok(None)
    }

    fn handle_mouse_event(&mut self, _mouse: MouseEvent) -> Result<Option<Action>> {
        Ok(None)
    }

    fn update(&mut self, _action: Action) -> Result<Option<Action>> {
        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()>;
}

/// The subtabs owned by one page.
pub trait SubTab: Copy + Default + PartialEq + Eq + StoreLifecycle + VariantArray {
    fn index(self) -> usize;

    fn title_key(self) -> &'static str;

    fn create(self, ctx: &ComponentContext) -> Result<Box<dyn SubTabComponent>>;
}

/// Shared ownership, switching, status and drawing for page-owned subtabs.
pub struct SubTabHost<T: SubTab> {
    ctx: ComponentContext,
    selected: StoreRef<T>,
    tabs: Vec<Option<Box<dyn SubTabComponent>>>,
}

impl<T: SubTab> SubTabHost<T> {
    pub fn new(ctx: &ComponentContext) -> Result<Self> {
        let selected = ctx.stores.get_or_register(|| Ok(T::default()))?;
        Ok(Self { ctx: ctx.clone(), selected, tabs: T::VARIANTS.iter().map(|_| None).collect() })
    }

    pub fn selected(&self) -> T {
        self.selected.snapshot()
    }

    pub fn start(&mut self) -> Result<()> {
        let selected = self.selected();
        self.ensure(selected)
    }

    pub fn ensure(&mut self, tab: T) -> Result<()> {
        let slot = tab.index();
        if self.tabs[slot].is_none() {
            let mut component = tab.create(&self.ctx)?;
            component.start()?;
            self.tabs[slot] = Some(component);
        }
        Ok(())
    }

    pub fn active(&self) -> &dyn SubTabComponent {
        self.tabs[self.selected().index()].as_deref().expect("active subtab must be started")
    }

    pub fn active_mut(&mut self) -> &mut dyn SubTabComponent {
        let index = self.selected().index();
        self.tabs[index].as_deref_mut().expect("active subtab must be started")
    }

    pub fn activate(&mut self, tab: T) -> Result<Option<Action>> {
        self.ensure(tab)?;
        let previous = self.selected();
        if previous != tab
            && let Some(component) = self.tabs[previous.index()].as_mut()
        {
            component.deactivate();
        }
        self.selected.update(|selected| *selected = tab);
        self.active_mut().activate()
    }

    pub fn activate_selected(&mut self) -> Result<Option<Action>> {
        let selected = self.selected();
        self.activate(selected)
    }

    pub fn switch(&mut self, forward: bool) -> Result<Option<Action>> {
        let current = self.selected().index();
        let count = T::VARIANTS.len();
        let next_index =
            if forward { (current + 1) % count } else { (current + count - 1) % count };
        let action = self.activate(T::VARIANTS[next_index])?;
        self.ctx.actions.send(Action::RefreshShortcuts)?;
        Ok(action)
    }

    pub fn shortcuts(&self) -> Vec<Shortcut> {
        let mut shortcuts = vec![Shortcut::new(vec![
            Fragment::key(key::SHIFT_TAB),
            Fragment::label("shortcuts.tab").compact_sep("/"),
            Fragment::key(key::TAB),
        ])];
        shortcuts.extend(self.active().shortcuts());
        shortcuts
    }

    pub fn handle_key_event(&mut self, key: KeyEvent) -> Result<Option<Action>> {
        match (key.code, key.modifiers) {
            (KeyCode::Tab, KeyModifiers::NONE) => self.switch(true),
            (KeyCode::BackTab, KeyModifiers::SHIFT | KeyModifiers::NONE) => self.switch(false),
            _ => self.active_mut().handle_key_event(key),
        }
    }

    pub fn handle_mouse_event(&mut self, mouse: MouseEvent) -> Result<Option<Action>> {
        self.active_mut().handle_mouse_event(mouse)
    }

    pub fn update(&mut self, action: Action) -> Result<Option<Action>> {
        // Inactive subtabs receive what idle tabs receive, plus the ticks that keep them moving.
        if matches!(action, Action::Tick) || action.broadcasts_to_idle() {
            self.broadcast(action)?;
            return Ok(None);
        }
        self.active_mut().update(action)
    }

    /// Deliver an action to every initialized subtab.
    pub fn broadcast(&mut self, action: Action) -> Result<()> {
        for component in self.tabs.iter_mut().flatten() {
            if let Some(next) = component.update(action.clone())? {
                self.ctx.actions.send(next)?;
            }
        }
        Ok(())
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let selected = self.selected();
        let mut title = Vec::with_capacity(2 * T::VARIANTS.len() + 1);
        title.push(Span::raw(TOP_TITLE_LEFT));
        for (index, &tab) in T::VARIANTS.iter().enumerate() {
            if index > 0 {
                title.push(" │ ".dark_gray());
            }
            let label = rust_i18n::t!(tab.title_key()).into_owned();
            title.push(if selected == tab { label.cyan() } else { Span::raw(label) });
        }
        title.push(Span::raw(TOP_TITLE_RIGHT));
        let mut block = Block::bordered().border_type(BorderType::Rounded).title(Line::from(title));
        if let Some(status) = self.active().status_title() {
            block = block.title_top(status.right_aligned());
        }
        let content_area = block.inner(area);
        frame.render_widget(block, area);

        self.active_mut().draw(frame, content_area)
    }
}

#[cfg(test)]
impl<T: SubTab> SubTabHost<T> {
    pub fn get(&self, tab: T) -> Option<&dyn SubTabComponent> {
        self.tabs[tab.index()].as_deref()
    }
}
