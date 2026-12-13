mod editing;
mod operations;
mod render;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use anyhow::Result;
use crossterm::event::{KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::text::{Line, Span};
use ratatui::widgets::ListState;
use strum::IntoEnumIterator;
use tokio::sync::mpsc::UnboundedSender;

pub use self::editing::OverrideFormComponent;
use self::operations::Operation;
use super::delete::DeleteFlow;
use super::{ManageSubTab, Selection};
use crate::app::action::{Action, ManageAction};
use crate::components::{ComponentContext, SubTabComponent};
use crate::store::manage::overrides::{OverrideEntry, OverrideStorage};
use crate::store::manage::profile::ProfileStorage;
use crate::ui::scrollable_navigator::ScrollableNavigator;
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::symbols::arrow;

struct OverrideSummary {
    id: String,
    path: PathBuf,
    name: String,
}

impl From<OverrideEntry> for OverrideSummary {
    fn from(entry: OverrideEntry) -> Self {
        Self { id: entry.id, path: entry.path, name: entry.metadata.name }
    }
}

pub(super) struct OverrideComponent {
    actions: UnboundedSender<Action>,
    override_storage: OverrideStorage,
    profile_storage: ProfileStorage,

    entries: Vec<OverrideSummary>,
    users_by_override: HashMap<String, Vec<String>>,
    bindings_incomplete: bool,
    scan_warning: Option<String>,

    navigator: ScrollableNavigator,
    state: ListState,
    delete: DeleteFlow,
}

impl OverrideComponent {
    pub(super) fn new(ctx: &ComponentContext) -> Self {
        Self {
            actions: ctx.actions.clone(),
            override_storage: OverrideStorage::for_current_user(),
            profile_storage: ProfileStorage::for_current_user(),

            entries: Vec::new(),
            users_by_override: HashMap::new(),
            bindings_incomplete: false,
            scan_warning: None,

            navigator: ScrollableNavigator { focused: Some(0), ..Default::default() },
            state: ListState::default(),
            delete: DeleteFlow::default(),
        }
    }

    fn scan(&mut self, selection: Selection<'_>) {
        let profiles = self.load_profile_bindings();
        self.bindings_incomplete = profiles.is_some();
        let overrides = self.load_overrides();
        self.scan_warning = match (profiles, overrides) {
            (Some(a), Some(b)) => Some(format!("{a}\n{b}")),
            (a, b) => a.or(b),
        };
        selection.restore(
            &mut self.navigator.focused,
            self.entries.iter().map(|entry| entry.id.as_str()),
        );
    }

    fn load_profile_bindings(&mut self) -> Option<String> {
        let scan = match self.profile_storage.scan() {
            Ok(scan) => scan,
            Err(error) => return Some(ManageSubTab::Profile.scan_failed(&error)),
        };
        self.users_by_override.clear();
        for profile in scan.entries {
            // A Profile may reference the same Override more than once.
            for id in profile.metadata.overrides.into_iter().collect::<HashSet<_>>() {
                self.users_by_override.entry(id).or_default().push(profile.metadata.name.clone());
            }
        }
        ManageSubTab::Profile.scan_warning(&scan.errors)
    }

    fn load_overrides(&mut self) -> Option<String> {
        let scan = match self.override_storage.scan() {
            Ok(scan) => scan,
            Err(error) => return Some(ManageSubTab::Overrides.scan_failed(&error)),
        };
        self.entries = scan.entries.into_iter().map(OverrideSummary::from).collect();
        ManageSubTab::Overrides.scan_warning(&scan.errors)
    }

    fn users_of(&self, id: &str) -> &[String] {
        self.users_by_override.get(id).map(Vec::as_slice).unwrap_or_default()
    }

    fn selected_entry(&self) -> Option<&OverrideSummary> {
        let index = self.navigator.focused?;
        self.entries.get(index)
    }

    fn selected_id(&self) -> Option<&str> {
        self.selected_entry().map(|entry| entry.id.as_str())
    }
}

impl SubTabComponent for OverrideComponent {
    fn shortcuts(&self) -> Vec<Shortcut> {
        let mut shortcuts = vec![Shortcut::new(vec![
            Fragment::key(arrow::UP),
            Fragment::sep("/"),
            Fragment::key("PgUp").compact("PU"),
            Fragment::sep("/"),
            Fragment::key("g"),
            Fragment::label("shortcuts.nav").compact_sep("/"),
            Fragment::key("G"),
            Fragment::sep("/"),
            Fragment::key("PgDn").compact("PD"),
            Fragment::sep("/"),
            Fragment::key(arrow::DOWN),
        ])];
        if self.selected_entry().is_some() {
            shortcuts.extend(Operation::iter().map(Operation::shortcut));
        } else {
            shortcuts.push(Operation::Add.shortcut());
        }
        shortcuts
    }

    fn status_title(&self) -> Option<Line<'static>> {
        if self.entries.is_empty() {
            return None;
        }
        let mut line = Line::from(vec![
            Span::raw("("),
            Span::styled(
                self.navigator.focused.map_or("-".into(), |index| (index + 1).to_string()),
                Color::LightCyan,
            ),
            Span::raw("/"),
            Span::styled(self.entries.len().to_string(), Color::Cyan),
            Span::raw(")"),
        ]);
        // A running deletion shows its status next to the position.
        if let Some(status) = self.delete.status() {
            line.spans.push(Span::raw("  "));
            line.spans.extend(status.spans);
        }
        Some(line)
    }

    fn start(&mut self) -> Result<()> {
        self.scan(Selection::First);
        Ok(())
    }

    fn activate(&mut self) -> Result<Option<Action>> {
        let id = self.selected_id().map(str::to_owned);
        self.scan(id.as_deref().map_or(Selection::Keep, Selection::ById));
        Ok(None)
    }

    fn handle_key_event(&mut self, event: KeyEvent) -> Result<Option<Action>> {
        if self.delete.is_deleting() {
            return Ok(None);
        }
        // `G` arrives with SHIFT; only other modifiers are rejected here.
        if event.modifiers != KeyModifiers::NONE && event.modifiers != KeyModifiers::SHIFT {
            return Ok(None);
        }
        if self.navigator.handle_key_event(false, event).is_consumed() {
            return Ok(None);
        }
        let action = Operation::for_key(event).and_then(|operation| self.run_operation(operation));
        Ok(action)
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::Tick => self.poll_deletion(),
            Action::Manage(ManageAction::OverrideSaved(id)) => {
                self.scan(Selection::ById(&id));
                Ok(Some(Action::RefreshShortcuts))
            }
            _ => Ok(None),
        }
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        self.draw_overrides(frame, area);
        Ok(())
    }
}
