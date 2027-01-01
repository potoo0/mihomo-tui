mod form;
mod operations;
mod overrides;
mod render;
#[cfg(test)]
mod tests;
mod view;

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use crossterm::event::{KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, ListState, Paragraph};
use rust_i18n::t;
use strum::IntoEnumIterator;
use tempfile::{Builder, NamedTempFile};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;

pub use self::form::ProfileFormComponent;
use self::operations::Operation;
pub use self::overrides::ProfileOverridesComponent;
pub use self::view::{ProfileViewComponent, current_digest};
use super::applied::AppliedProfile;
use super::delete::DeleteFlow;
use super::{ManageSubTab, Selection, WARNING_PREFIX, draw_scan_warning, field_label, path_line};
use crate::app::action::{Action, ManageAction};
use crate::components::{ComponentContext, SubTabComponent};
use crate::store::manage::applied::AppliedState;
use crate::store::manage::profile::{
    ProfileEntry, ProfileMetadata, ProfileSource, ProfileSourceKind, ProfileStorage,
};
use crate::ui::scrollable_navigator::ScrollableNavigator;
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::symbols::arrow;
use crate::utils::editor::resolve_viewer;

pub(super) struct ProfileComponent {
    // Configuration and shared handles.
    actions: UnboundedSender<Action>,
    can_apply: bool,
    profile_storage: ProfileStorage,

    // The Profile an Apply wrote last, classified against the configuration file.
    applied_profile: AppliedProfile,
    applied: AppliedState,

    // The list, its selection, and the overrides bound to the selected Profile.
    profiles: Vec<ProfileEntry>,
    navigator: ScrollableNavigator,
    state: ListState,
    override_names: HashMap<String, String>,
    selected_override_summary: Line<'static>,

    // Source updates and deletions in flight.
    pending_update: Option<PendingUpdate>,
    last_update: Option<UpdateResult>,
    delete: DeleteFlow,
    scan_warning: Option<String>,
}

struct PendingUpdate {
    profile_id: String,
    result: oneshot::Receiver<Result<()>>,
}

struct UpdateResult {
    profile_id: String,
    result: Result<(), String>,
}

impl ProfileComponent {
    pub(super) fn new(ctx: &ComponentContext) -> Self {
        Self {
            actions: ctx.actions.clone(),
            can_apply: ctx.config.manage.is_some(),
            profile_storage: ProfileStorage::for_current_user(),

            applied_profile: AppliedProfile::new(&ctx.config),
            applied: AppliedState::None,

            profiles: Vec::new(),
            navigator: ScrollableNavigator { focused: Some(0), ..Default::default() },
            state: ListState::default(),
            override_names: HashMap::new(),
            selected_override_summary: Line::default(),

            pending_update: None,
            last_update: None,
            delete: DeleteFlow::default(),
            scan_warning: None,
        }
    }

    #[cfg(test)]
    pub(super) fn with_storage(ctx: &ComponentContext, storage: ProfileStorage) -> Self {
        Self { profile_storage: storage, ..Self::new(ctx) }
    }

    fn scan(&mut self, selection: Selection<'_>) {
        self.load_override_names();
        self.load_profiles();
        selection.restore(
            &mut self.navigator.focused,
            self.profiles.iter().map(|entry| entry.id.as_str()),
        );
        self.refresh_override_summary();
        self.refresh_applied();
    }

    fn load_override_names(&mut self) {
        self.override_names = self
            .profile_storage
            .override_storage()
            .scan()
            .unwrap_or_default()
            .entries
            .into_iter()
            .map(|entry| (entry.id, entry.metadata.name))
            .collect();
    }

    fn load_profiles(&mut self) {
        match self.profile_storage.scan() {
            Ok(scan) => {
                self.scan_warning = ManageSubTab::Profile.scan_warning(&scan.errors);
                self.profiles = scan.entries;
            }
            Err(error) => {
                self.scan_warning = Some(ManageSubTab::Profile.scan_failed(&error));
            }
        }
    }

    fn refresh_applied(&mut self) {
        self.applied = self.applied_profile.refresh();
    }

    fn selected_profile(&self) -> Option<&ProfileEntry> {
        let index = self.navigator.focused?;
        self.profiles.get(index)
    }
}

impl SubTabComponent for ProfileComponent {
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
        if self.selected_profile().is_some() {
            shortcuts.extend(
                Operation::iter()
                    .filter(|operation| *operation != Operation::Apply || self.can_apply)
                    .map(Operation::shortcut),
            );
        } else {
            shortcuts.push(Operation::Add.shortcut());
        }
        shortcuts
    }

    fn status_title(&self) -> Option<Line<'static>> {
        if self.profiles.is_empty() {
            return None;
        }
        let mut line = Line::from(vec![
            Span::raw("("),
            Span::styled(
                self.navigator.focused.map_or("-".into(), |index| (index + 1).to_string()),
                Color::LightCyan,
            ),
            Span::raw("/"),
            Span::styled(self.profiles.len().to_string(), Color::Cyan),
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
        let id = self.selected_profile().map(|profile| profile.id.clone());
        self.scan(id.as_deref().map_or(Selection::Keep, Selection::ById));
        Ok(None)
    }

    fn handle_key_event(&mut self, key: KeyEvent) -> Result<Option<Action>> {
        if self.delete.is_deleting() {
            return Ok(None);
        }
        // `G` arrives with SHIFT; only other modifiers are rejected here.
        if key.modifiers != KeyModifiers::NONE && key.modifiers != KeyModifiers::SHIFT {
            return Ok(None);
        }
        let before = self.navigator.focused;
        if self.navigator.handle_key_event(false, key).is_consumed() {
            if self.navigator.focused != before {
                self.refresh_override_summary();
            }
            return Ok(None);
        }
        let action = Operation::for_key(key).and_then(|operation| self.run_operation(operation));
        Ok(action)
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::Tick => {
                if let Some(action) = self.poll_deletion()? {
                    return Ok(Some(action));
                }
                self.poll_update()
            }
            Action::LanguageChanged(_) => self.refresh_override_summary(),
            Action::Manage(ManageAction::ProfileApplied) => self.refresh_applied(),
            Action::Manage(ManageAction::ProfileSaved(id)) => {
                self.clear_last_update(&id);
                self.scan(Selection::ById(&id));
                return Ok(Some(Action::RefreshShortcuts));
            }
            _ => {}
        }
        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let area = draw_scan_warning(frame, area, self.scan_warning.as_deref());
        if self.profiles.is_empty() {
            frame.render_widget(
                Paragraph::new(t!("ui.empty").dark_gray()).alignment(Alignment::Center),
                area,
            );
            return Ok(());
        }
        let [list, divider, _gap, details] = Layout::horizontal([
            Constraint::Percentage(40),
            Constraint::Length(1),
            Constraint::Length(2),
            Constraint::Min(0),
        ])
        .areas(area);
        self.draw_list(frame, list);
        frame.render_widget(Block::new().borders(Borders::LEFT), divider);
        // Override the divider as the scrollbar track so the list keeps its full width.
        self.navigator.render(frame, divider);
        self.draw_details(frame, details);
        Ok(())
    }
}

fn unavailable_override<'a>(name: impl Into<Cow<'a, str>>) -> [Span<'a>; 2] {
    [WARNING_PREFIX.yellow(), Span::raw(name).yellow()]
}

fn profile_lines<'a>(
    metadata: &'a ProfileMetadata,
    directory: Option<&Path>,
    width: u16,
) -> Vec<Line<'a>> {
    let [label, separator] = field_label("ui.name");
    let mut lines = vec![Line::from(vec![label, separator, metadata.name.as_str().cyan().bold()])];
    if let Some(directory) = directory {
        lines.push(path_line("ui.path", directory, width));
    }
    lines.push(match &metadata.source {
        ProfileSource::Url { .. } => {
            let [label, separator] = field_label("profile.field.source");
            Line::from(vec![label, separator, Span::raw(t!(<&str>::from(ProfileSourceKind::Url)))])
        }
        ProfileSource::File { path } => path_line("profile.field.source", path, width),
    });
    lines
}

pub(super) fn poll<T>(rx: &mut oneshot::Receiver<Result<T>>) -> Option<Result<T>> {
    match rx.try_recv() {
        Ok(result) => Some(result),
        Err(oneshot::error::TryRecvError::Empty) => None,
        Err(oneshot::error::TryRecvError::Closed) => {
            Some(Err(anyhow::anyhow!("Profile task stopped")))
        }
    }
}

fn open_yaml_preview(prefix: &str, yaml: &str) -> Result<(NamedTempFile, Action)> {
    let mut file = Builder::new()
        .prefix(prefix)
        .suffix(".yaml")
        .tempfile()
        .context("Could not create the preview file")?;
    file.write_all(yaml.as_bytes()).context("Could not write the preview file")?;
    let action = Action::SpawnExternalEditor {
        editor: resolve_viewer(),
        filepath: file.path().to_path_buf(),
    };
    Ok((file, action))
}
