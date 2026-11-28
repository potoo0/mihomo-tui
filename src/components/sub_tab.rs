use anyhow::Result;
use crossterm::event::{KeyEvent, MouseEvent};
use ratatui::Frame;
use ratatui::layout::Rect;

use crate::app::action::Action;
use crate::ui::shortcut::Shortcut;

/// Generate shared and mutable accessors for the selected, initialized subtab.
macro_rules! active_sub_tab {
    ($($variant:path => $field:ident),+ $(,)?) => {
        fn active(&self) -> &dyn $crate::components::SubTabComponent {
            match self.selected() {
                $(
                    $variant => self.$field
                        .as_ref()
                        .expect("active subtab must be started"),
                )+
            }
        }

        fn active_mut(&mut self) -> &mut dyn $crate::components::SubTabComponent {
            match self.selected() {
                $(
                    $variant => self.$field
                        .as_mut()
                        .expect("active subtab must be started"),
                )+
            }
        }
    };
}

pub(super) use active_sub_tab;

/// A page-owned subtab, with no global component identity or root registration.
pub trait SubTabComponent {
    fn shortcuts(&self) -> Vec<Shortcut> {
        vec![]
    }

    /// Start loading once, when the parent first creates this subtab.
    fn start(&mut self) -> Result<()> {
        Ok(())
    }

    /// Restore shared UI state whenever this subtab becomes visible.
    fn activate(&mut self) -> Result<Option<Action>> {
        Ok(None)
    }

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
