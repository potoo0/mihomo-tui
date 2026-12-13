use std::path::Path;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use strum::VariantArray;
use throbber_widgets_tui::ThrobberState;
use tokio::sync::oneshot;

use super::tabs::{
    EditorTab, TabContent, TabContext, TabKeyOutcome, ValidationOutcome, create_tabs,
};
use crate::app::action::Action;
use crate::store::manage::overrides::OverrideMetadata;
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::symbols::key;

pub(super) struct Draft {
    pub(super) id: Option<String>,
    pub(super) metadata: OverrideMetadata,
    pub(super) active_tab: EditorTab,
    pub(super) tabs: [Box<dyn TabContent>; EditorTab::COUNT],
    pub(super) error: Option<String>,
    pub(super) pending_save: Option<oneshot::Receiver<Result<String>>>,
    pub(super) throbber: ThrobberState,
}

impl Draft {
    pub(super) fn new(id: Option<String>, metadata: OverrideMetadata) -> Self {
        Self {
            tabs: create_tabs(&metadata.name, id.is_none()),
            id,
            metadata,
            active_tab: EditorTab::default(),
            error: None,
            pending_save: None,
            throbber: ThrobberState::default(),
        }
    }

    pub(super) fn shortcuts(&self) -> Vec<Shortcut> {
        if self.pending_save.is_some() {
            return Vec::new();
        }
        let mut shortcuts = vec![Shortcut::new(vec![
            Fragment::key(key::SHIFT_TAB),
            Fragment::label("shortcuts.tab").compact_sep("/"),
            Fragment::key(key::TAB),
        ])];
        shortcuts.extend(self.tabs[self.active_tab.index()].shortcuts());
        shortcuts.push(Shortcut::key_label(key::ENTER, "shortcuts.save"));
        shortcuts.push(Shortcut::key_label("Esc", "shortcuts.cancel"));
        shortcuts
    }

    pub(super) fn handle_key(&mut self, event: KeyEvent) -> Result<TabKeyOutcome> {
        let context = TabContext::new(&mut self.metadata, &mut self.error);
        let outcome = self.tabs[self.active_tab.index()].handle_key(context, event)?;
        if !matches!(outcome, TabKeyOutcome::Ignored) {
            return Ok(outcome);
        }
        let step = match event.code {
            KeyCode::Tab if event.modifiers == KeyModifiers::NONE => 1,
            KeyCode::BackTab
                if matches!(event.modifiers, KeyModifiers::SHIFT | KeyModifiers::NONE) =>
            {
                -1
            }
            _ => return Ok(TabKeyOutcome::Ignored),
        };
        Ok(self.switch_tab(step))
    }

    fn switch_tab(&mut self, step: isize) -> TabKeyOutcome {
        if self.validate_tab(self.active_tab) == ValidationOutcome::Invalid {
            return TabKeyOutcome::Consumed;
        }
        self.active_tab = self.active_tab.step(step);
        self.tabs[self.active_tab.index()].activate(&self.metadata);
        self.error = None;
        TabKeyOutcome::Action(Action::RefreshShortcuts)
    }

    fn validate_tab(&mut self, tab: EditorTab) -> ValidationOutcome {
        let outcome = self.tabs[tab.index()].validate(&self.metadata);
        if outcome == ValidationOutcome::Invalid {
            self.active_tab = tab;
        }
        outcome
    }

    /// Validates the active tab first and stops at the first invalid tab.
    pub(super) fn validate_tabs(&mut self) -> ValidationOutcome {
        let active = self.active_tab;
        let other_tabs = EditorTab::VARIANTS.iter().copied().filter(|&tab| tab != active);
        for tab in std::iter::once(active).chain(other_tabs) {
            if self.validate_tab(tab) == ValidationOutcome::Invalid {
                return ValidationOutcome::Invalid;
            }
        }
        ValidationOutcome::Valid
    }

    pub(super) fn finish_external_editor(&mut self, filepath: &Path) -> Option<Action> {
        let context = TabContext::new(&mut self.metadata, &mut self.error);
        match self.tabs[self.active_tab.index()].finish_external_editor(filepath, context) {
            Ok(false) => return None,
            Ok(true) => {
                if self.active_tab == EditorTab::Yaml {
                    for tab in &mut self.tabs {
                        tab.reload(&self.metadata);
                    }
                }
            }
            Err(error) => self.error = Some(error.root_cause().to_string()),
        }
        Some(Action::RefreshShortcuts)
    }
}
