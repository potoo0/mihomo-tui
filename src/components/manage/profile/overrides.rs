use std::collections::HashSet;
use std::sync::Arc;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use indexmap::IndexMap;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::symbols::line::{CROSS, HORIZONTAL};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Borders, List, ListState, Paragraph, Wrap};
use tempfile::NamedTempFile;
use throbber_widgets_tui::ThrobberState;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;

use super::{open_yaml_preview, poll, unavailable_override};
use crate::app::action::{Action, ManageAction};
use crate::components::manage::{ManagePopupId, ManageSubTab, notice_line};
use crate::components::{Component, ComponentContext, PopupComponent, PopupId};
use crate::shortcut;
use crate::store::manage::overrides::{OverrideScan, OverrideStorage};
use crate::store::manage::profile::{ProfileEntry, ProfileStorage};
use crate::ui::layout::{popup_area, top_title_line_text};
use crate::ui::scrollable_navigator::ScrollableNavigator;
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::status::{Status, StatusWidget};
use crate::ui::symbols::{arrow, key};

pub struct ProfileOverridesComponent {
    storage: ProfileStorage,
    actions: UnboundedSender<Action>,

    draft: Option<Draft>,

    pending: Option<oneshot::Receiver<Result<()>>>,
    throbber: ThrobberState,

    error: Option<String>,

    external_view: Option<NamedTempFile>,
}

struct Preview {
    id: String,
    yaml: Result<String>,
}

struct Draft {
    profile: Arc<ProfileEntry>,

    bindings: Vec<String>,
    // Unbound IDs in scan order. Reordering bindings does not change this list.
    available: Vec<String>,
    overrides: IndexMap<String, String>,

    navigator: ScrollableNavigator,
    state: ListState,

    preview: Option<Preview>,
    warning: Option<String>,
}

impl Draft {
    fn new(profile: Arc<ProfileEntry>, scan: Result<OverrideScan>) -> Self {
        let (overrides, warning) = match scan {
            Ok(scan) => {
                let warning = ManageSubTab::Overrides.scan_warning(&scan.errors);
                let overrides =
                    scan.entries.into_iter().map(|entry| (entry.id, entry.metadata.name)).collect();
                (overrides, warning)
            }
            Err(error) => (IndexMap::new(), Some(ManageSubTab::Overrides.scan_failed(&error))),
        };
        let bindings = profile.metadata.overrides.clone();
        let mut draft = Self {
            profile,
            bindings,
            available: Vec::new(),
            overrides,
            navigator: ScrollableNavigator { focused: Some(0), ..Default::default() },
            state: ListState::default(),
            preview: None,
            warning,
        };
        draft.refresh_available();
        draft
    }

    fn refresh_available(&mut self) {
        let bound: HashSet<_> = self.bindings.iter().collect();
        self.available.clear();
        self.available.extend(self.overrides.keys().filter(|id| !bound.contains(id)).cloned());
    }

    fn len(&self) -> usize {
        self.bindings.len() + self.available.len()
    }

    /// Re-sync the navigator with the current list length using the last known
    /// viewport, so keys handled before a redraw cannot move focus past the end.
    fn sync_length(&mut self) {
        let viewport = self.navigator.scroller.viewport_content_length();
        self.navigator.length(self.len(), viewport);
    }

    fn selected_id(&self) -> Option<&str> {
        let selected = self.navigator.focused?;
        if let Some(id) = self.bindings.get(selected) {
            return Some(id);
        }
        self.available.get(selected - self.bindings.len()).map(String::as_str)
    }

    fn toggle_binding(&mut self) -> bool {
        let Some(selected) = self.navigator.focused else { return false };
        // Toggling moves the item to the other section. Keep the cursor nearby
        // instead of following it, so the viewport never jumps a page.
        if selected < self.bindings.len() {
            self.bindings.remove(selected);
            self.refresh_available();
            // The next binding takes this row; an unavailable one leaves the list
            // entirely, so clamp.
            self.navigator.focused = Some(selected.min(self.len().saturating_sub(1)));
        } else {
            let index = selected - self.bindings.len();
            if index >= self.available.len() {
                return false;
            }
            self.bindings.push(self.available.remove(index));
            // The next unbound item takes this row, so advance to keep binding downwards.
            self.navigator.focused = Some((selected + 1).min(self.len().saturating_sub(1)));
        }
        true
    }

    fn reorder(&mut self, step: isize) {
        let Some(selected) = self.navigator.focused else { return };
        if selected >= self.bindings.len() {
            return;
        }
        if let Some(next) =
            selected.checked_add_signed(step).filter(|&next| next < self.bindings.len())
        {
            self.bindings.swap(selected, next);
            self.navigator.focused = Some(next);
        }
    }

    fn refresh_preview(&mut self, storage: &OverrideStorage) {
        let Some(id) = self.selected_id() else {
            self.preview = None;
            return;
        };
        if self.preview.as_ref().is_none_or(|preview| preview.id != id) {
            self.preview = Some(Preview { id: id.to_owned(), yaml: storage.load_yaml(id) });
        }
    }

    fn preview_yaml(&self) -> Option<&str> {
        self.preview.as_ref()?.yaml.as_deref().ok()
    }

    fn draw_list(&mut self, frame: &mut Frame, area: Rect) {
        let Some(id) = self.selected_id() else {
            frame.render_widget(Paragraph::new(rust_i18n::t!("ui.none")).dark_gray(), area);
            return;
        };
        let highlight = if self.overrides.contains_key(id) { Color::Cyan } else { Color::Yellow };
        self.navigator.length(self.len(), usize::from(area.height));
        if let Some(focused) = self.navigator.focused {
            self.navigator.focus(focused);
        }
        let position = self.navigator.scroller.pos();
        let end = self.navigator.scroller.end_pos();
        let rows = (position..end).map(|index| {
            let (marker, id) = if index < self.bindings.len() {
                ("[x] ", &self.bindings[index])
            } else {
                ("[ ] ", &self.available[index - self.bindings.len()])
            };
            match self.overrides.get(id) {
                Some(name) => Line::from(vec![marker.into(), name.as_str().into()]),
                None => {
                    let [fallback, name] = unavailable_override(id.as_str());
                    Line::from(vec![marker.into(), fallback, name])
                }
            }
        });
        let list = List::new(rows)
            .highlight_symbol("› ")
            .highlight_style(Style::default().fg(highlight).bold());
        *self.state.selected_mut() =
            self.navigator.focused.map(|index| index.saturating_sub(position));
        frame.render_stateful_widget(list, area, &mut self.state);
    }

    fn draw_preview(&self, frame: &mut Frame, area: Rect) {
        let preview = match self.preview.as_ref().map(|preview| &preview.yaml) {
            Some(Ok(yaml)) => Paragraph::new(yaml.as_str()),
            Some(Err(error)) => {
                Paragraph::new(notice_line(error.to_string())).wrap(Wrap { trim: true })
            }
            None => Paragraph::new(rust_i18n::t!("ui.none")).dark_gray(),
        };
        frame.render_widget(preview, area);
    }
}

impl ProfileOverridesComponent {
    pub fn new(ctx: &ComponentContext) -> Self {
        Self {
            storage: ProfileStorage::for_current_user(),
            actions: ctx.actions.clone(),

            draft: None,

            pending: None,
            throbber: ThrobberState::default(),

            error: None,

            external_view: None,
        }
    }

    fn save(&mut self) -> Option<Action> {
        let draft = self.draft.as_ref()?;
        if draft.bindings == draft.profile.metadata.overrides {
            return Some(self.close_action());
        }
        let id = draft.profile.id.clone();
        let bindings = draft.bindings.clone();
        let storage = self.storage.clone();
        let (tx, rx) = oneshot::channel();
        self.error = None;
        self.throbber = ThrobberState::default();
        self.pending = Some(rx);
        tokio::task::spawn_blocking(move || {
            let _ = tx.send(storage.update_overrides(&id, bindings));
        });
        Some(Action::RefreshShortcuts)
    }
}

impl PopupComponent for ProfileOverridesComponent {
    fn popup_id(&self) -> PopupId {
        PopupId::Manage(ManagePopupId::ProfileOverrides)
    }
}

impl Component for ProfileOverridesComponent {
    fn shortcuts(&self) -> Vec<Shortcut> {
        let Some(draft) = self.draft.as_ref().filter(|_| self.pending.is_none()) else {
            return Vec::new();
        };
        let mut shortcuts = Vec::new();
        if draft.selected_id().is_some() {
            shortcuts.push(Shortcut::new(vec![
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
            ]));
            shortcuts.push(Shortcut::key_label("Space", "shortcuts.toggle_binding"));
        }
        if draft.navigator.focused.is_some_and(|selected| selected < draft.bindings.len())
            && draft.bindings.len() > 1
        {
            shortcuts.push(Shortcut::new(vec![
                Fragment::key("C-"),
                Fragment::key(arrow::UP),
                Fragment::label("shortcuts.reorder").compact_sep("/"),
                Fragment::key("C-"),
                Fragment::key(arrow::DOWN),
            ]));
        }
        if draft.preview_yaml().is_some() {
            shortcuts.push(shortcut!("view", 0));
        }
        shortcuts.extend([
            Shortcut::key_label(key::ENTER, "shortcuts.save"),
            Shortcut::key_label("Esc", "shortcuts.cancel"),
        ]);
        shortcuts
    }

    fn handle_key_event(&mut self, event: KeyEvent) -> Result<Option<Action>> {
        let Some(draft) = self.draft.as_mut().filter(|_| self.pending.is_none()) else {
            return Ok(None);
        };
        draft.sync_length();
        match (event.code, event.modifiers) {
            (KeyCode::Esc, KeyModifiers::NONE) => return Ok(Some(self.close_action())),
            (KeyCode::Enter, KeyModifiers::NONE) => return Ok(self.save()),
            (KeyCode::Up | KeyCode::Char('k'), KeyModifiers::CONTROL) => draft.reorder(-1),
            (KeyCode::Down | KeyCode::Char('j'), KeyModifiers::CONTROL) => draft.reorder(1),
            (KeyCode::Char(' '), KeyModifiers::NONE) => {
                if draft.toggle_binding() {
                    self.error = None;
                }
            }
            (KeyCode::Char('v'), KeyModifiers::NONE) => {
                let Some(yaml) = draft.preview_yaml() else { return Ok(None) };
                let action = match open_yaml_preview("mihomo-override-preview-", yaml) {
                    Ok((file, action)) => {
                        self.external_view = Some(file);
                        action
                    }
                    Err(error) => Action::Error(("actions.view_preview", error).into()),
                };
                return Ok(Some(action));
            }
            // Space is intercepted above, so the navigator only sees plain navigation.
            // `G` arrives with SHIFT.
            (_, KeyModifiers::NONE | KeyModifiers::SHIFT)
                if draft.navigator.handle_key_event(false, event).is_consumed() => {}
            _ => return Ok(None),
        }
        draft.refresh_preview(&self.storage.override_storage());
        Ok(Some(Action::RefreshShortcuts))
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::Manage(ManageAction::ProfileOverridesRequest(profile))
                if self.pending.is_none() =>
            {
                let storage = self.storage.override_storage();
                let mut draft = Draft::new(profile, storage.scan());
                draft.refresh_preview(&storage);
                self.draft = Some(draft);
                self.error = None;
                Ok(Some(Action::RefreshShortcuts))
            }
            Action::SpawnExternalEditor { filepath, .. } => {
                drop(self.external_view.take_if(|file| file.path() == filepath));
                Ok(None)
            }
            Action::Tick => {
                let Some(pending) = self.pending.as_mut() else { return Ok(None) };
                self.throbber.calc_next();
                let Some(result) = poll(pending) else { return Ok(None) };
                self.pending = None;
                match result {
                    Ok(()) => {
                        if let Some(draft) = &self.draft {
                            self.actions.send(
                                ManageAction::ProfileSaved(draft.profile.id.clone()).into(),
                            )?;
                        }
                        Ok(Some(self.close_action()))
                    }
                    Err(error) => {
                        self.error = Some(format!("{error:#}"));
                        Ok(Some(Action::RefreshShortcuts))
                    }
                }
            }
            _ => Ok(None),
        }
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let Some(draft) = self.draft.as_mut() else { return Ok(()) };
        let area = popup_area(frame, area, Constraint::Max(92), Constraint::Percentage(72));
        let title = rust_i18n::t!("titles.profile_overrides", name = draft.profile.metadata.name);
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Color::LightBlue)
            .title(top_title_line_text(title, Style::default()));
        let content = block.inner(area);
        frame.render_widget(block, area);

        let status = if self.pending.is_some() {
            Some(StatusWidget::new(Status::Saving).line(&self.throbber).right_aligned())
        } else if let Some(error) = &self.error {
            Some(Line::from(error.as_str()).light_red())
        } else {
            draft.warning.as_deref().map(notice_line)
        };
        let lists = if let Some(status) = status {
            let [lists, status_area] =
                Layout::vertical([Constraint::Min(0), Constraint::Length(2)]).areas(content);
            frame.render_widget(Paragraph::new(status).wrap(Wrap { trim: true }), status_area);
            lists
        } else {
            content
        };
        let columns = Layout::horizontal([
            Constraint::Percentage(40),
            Constraint::Length(1),
            Constraint::Length(2),
            Constraint::Min(0),
        ]);
        let [_, divider, _, _] = columns.areas(lists);
        frame.render_widget(
            Block::new().borders(Borders::LEFT).border_style(Color::DarkGray),
            divider,
        );

        let [headings, separator, body] =
            Layout::vertical([Constraint::Length(1), Constraint::Length(1), Constraint::Min(0)])
                .areas(lists);
        let [list_heading, _, gap, preview_heading] = columns.areas(headings);
        let title =
            format!("{} {}/{}", rust_i18n::t!("ui.overrides"), draft.bindings.len(), draft.len(),);
        frame.render_widget(Line::from(title).cyan(), list_heading);
        frame
            .render_widget(Line::from(rust_i18n::t!("profile.overrides.preview")), preview_heading);
        let separator_line = Line::from(vec![
            HORIZONTAL.repeat(usize::from(list_heading.width)).into(),
            CROSS.into(),
            HORIZONTAL.repeat(usize::from(gap.width + preview_heading.width)).into(),
        ]);
        frame.render_widget(separator_line.dark_gray(), separator);

        let [list, divider, _, preview] = columns.areas(body);
        draft.draw_list(frame, list);
        // Override the divider as the scrollbar track so the list keeps its full width.
        draft.navigator.render(frame, divider);
        draft.draw_preview(frame, preview);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::store::manage::overrides::OverrideMetadata;
    use crate::store::manage::profile::{
        PROFILE_SOURCE_FILE, ProfileMetadata, ProfileSource, SourceSnapshot,
    };

    fn render(popup: &mut ProfileOverridesComponent) -> Result<()> {
        let mut terminal = Terminal::new(TestBackend::new(80, 20))?;
        terminal.draw(|frame| popup.draw(frame, frame.area()).unwrap())?;
        Ok(())
    }

    fn popup_with_overrides(count: usize) -> Result<ProfileOverridesComponent> {
        let directory = tempfile::tempdir()?;
        let storage = ProfileStorage::new(directory.path().to_path_buf());
        let overrides = storage.override_storage();
        for index in 0..count {
            overrides.create(&OverrideMetadata {
                name: format!("Override {index}"),
                ..Default::default()
            })?;
        }
        let metadata = ProfileMetadata {
            name: "Example".into(),
            source: ProfileSource::Url { url: "https://example.com/config".into() },
            overrides: Vec::new(),
        };
        let snapshot = SourceSnapshot::try_from(b"mixed-port: 7890\n".to_vec())?;
        let profile_id = storage.create(&metadata, &snapshot)?;
        let profile = Arc::new(storage.scan()?.entries.remove(0));
        assert_eq!(profile.id, profile_id);
        let (actions, _events) = tokio::sync::mpsc::unbounded_channel();
        let ctx = ComponentContext { actions, ..ComponentContext::test_ctx() };
        let mut popup =
            ProfileOverridesComponent { storage, ..ProfileOverridesComponent::new(&ctx) };
        popup.update(ManageAction::ProfileOverridesRequest(profile).into())?;
        Ok(popup)
    }

    #[test]
    fn list_scrolls_pages_and_keeps_the_selection_visible() -> Result<()> {
        let mut popup = popup_with_overrides(30)?;
        render(&mut popup)?;
        popup.handle_key_event(KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT))?;
        let draft = popup.draft.as_ref().unwrap();
        assert_eq!(draft.navigator.focused, Some(29));
        let scroller = &draft.navigator.scroller;
        assert!((scroller.pos()..scroller.end_pos()).contains(&29));

        popup.handle_key_event(KeyCode::PageUp.into())?;
        let draft = popup.draft.as_ref().unwrap();
        let focused = draft.navigator.focused.unwrap();
        let scroller = &draft.navigator.scroller;
        assert_eq!(focused, 29 - scroller.viewport_content_length());
        assert!((scroller.pos()..scroller.end_pos()).contains(&focused));
        Ok(())
    }

    #[test]
    fn unbinding_restores_scan_order_after_reordering() -> Result<()> {
        let mut popup = popup_with_overrides(4)?;
        let draft = popup.draft.as_mut().unwrap();
        let original = draft.available.clone();
        draft.navigator.focused = Some(2);
        assert!(draft.toggle_binding());
        draft.navigator.focused = Some(1);
        assert!(draft.toggle_binding());
        assert_eq!(draft.bindings, [original[2].clone(), original[0].clone()]);
        draft.navigator.focused = Some(1);
        draft.reorder(-1);
        assert_eq!(draft.available, [original[1].clone(), original[3].clone()]);
        assert!(draft.toggle_binding());
        assert_eq!(
            draft.available,
            [original[0].clone(), original[1].clone(), original[3].clone()]
        );
        assert!(draft.toggle_binding());
        assert_eq!(draft.available, original);
        Ok(())
    }

    #[test]
    fn toggle_keeps_the_viewport_in_place_instead_of_following_the_item() -> Result<()> {
        let mut popup = popup_with_overrides(30)?;
        render(&mut popup)?;
        popup.handle_key_event(KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT))?;
        let draft = popup.draft.as_ref().unwrap();
        let position = draft.navigator.scroller.pos();
        let rows = draft.available.clone();
        assert_eq!(rows.len(), 30);
        assert_eq!(draft.selected_id(), Some(rows[29].as_str()));

        // Binding moves the item up to the bound section; the cursor advances to the
        // next unbound row instead of following it, so the viewport does not move.
        popup.handle_key_event(KeyCode::Char(' ').into())?;
        render(&mut popup)?;
        let draft = popup.draft.as_ref().unwrap();
        assert_eq!(draft.bindings, std::slice::from_ref(&rows[29]));
        assert_eq!(draft.selected_id(), Some(rows[28].as_str()));
        assert_eq!(draft.navigator.scroller.pos(), position);
        Ok(())
    }

    #[test]
    fn scrollbar_replaces_the_divider_instead_of_covering_the_list() -> Result<()> {
        let mut popup = popup_with_overrides(30)?;
        let mut terminal = Terminal::new(TestBackend::new(80, 20))?;
        terminal.draw(|frame| popup.draw(frame, frame.area()).unwrap())?;
        let buffer = terminal.backend().buffer();
        // The popup is centered in the 80x20 terminal; its body starts at y=7.
        // Find the scrollbar column on the first body row and check the column to its
        // left (the list's last column) is still blank.
        let divider = (0..80)
            .find(|&x| buffer[(x, 7)].symbol() == "↑")
            .expect("expected a vertical scrollbar");
        assert_eq!(buffer[(divider - 1, 7)].symbol(), " ");

        let mut short = popup_with_overrides(2)?;
        let mut terminal = Terminal::new(TestBackend::new(80, 20))?;
        terminal.draw(|frame| short.draw(frame, frame.area()).unwrap())?;
        let buffer = terminal.backend().buffer();
        // Not scrollable: the divider is a plain line and no scrollbar is drawn.
        assert_eq!(buffer[(divider, 7)].symbol(), "│");
        Ok(())
    }

    #[tokio::test]
    async fn binding_popup_preserves_order_and_can_remove_missing_references() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let storage = ProfileStorage::new(directory.path().to_path_buf());
        let overrides = storage.override_storage();
        let alpha =
            overrides.create(&OverrideMetadata { name: "Alpha".into(), ..Default::default() })?;
        let beta =
            overrides.create(&OverrideMetadata { name: "Beta".into(), ..Default::default() })?;
        let beta_yaml = format!("{}# original comment\n", overrides.load_yaml(&beta)?);
        let beta_file = directory.path().join("overrides").join(format!("{beta}.yaml"));
        std::fs::write(&beta_file, &beta_yaml)?;
        let missing = "override-missing".to_owned();
        let metadata = ProfileMetadata {
            name: "Example".into(),
            source: ProfileSource::Url { url: "https://example.com/config".into() },
            overrides: vec![missing.clone()],
        };
        let source = b"rules: [MATCH,DIRECT]\n";
        let snapshot = SourceSnapshot::try_from(source.to_vec())?;
        let profile_id = storage.create(&metadata, &snapshot)?;
        let load =
            || -> Result<Arc<ProfileEntry>> { Ok(Arc::new(storage.scan()?.entries.remove(0))) };
        let (actions, mut events) = tokio::sync::mpsc::unbounded_channel();
        let ctx = ComponentContext { actions, ..ComponentContext::test_ctx() };
        let mut popup = ProfileOverridesComponent {
            storage: storage.clone(),
            ..ProfileOverridesComponent::new(&ctx)
        };

        popup.update(ManageAction::ProfileOverridesRequest(load()?).into())?;
        let mut terminal = Terminal::new(TestBackend::new(40, 4))?;
        let draft = popup.draft.as_mut().unwrap();
        terminal.draw(|frame| draft.draw_list(frame, frame.area()))?;
        let marker = &terminal.backend().buffer()[(6, 0)];
        assert_eq!(marker.symbol(), "⚠");
        assert_eq!(marker.fg, Color::Yellow);
        terminal.draw(|frame| draft.draw_preview(frame, frame.area()))?;
        let marker = &terminal.backend().buffer()[(0, 0)];
        assert_eq!(marker.symbol(), "⚠");
        assert_eq!(marker.fg, Color::Yellow);
        assert!(popup.handle_key_event(KeyCode::Char('v').into())?.is_none());
        popup.handle_key_event(KeyCode::Char(' ').into())?;
        let cancel = popup.handle_key_event(KeyCode::Esc.into())?;
        assert!(matches!(cancel, Some(Action::Unfocus(_))));
        assert_eq!(load()?.metadata.overrides, [missing]);
        drop(popup);

        let mut popup = ProfileOverridesComponent {
            storage: storage.clone(),
            ..ProfileOverridesComponent::new(&ctx)
        };
        popup.update(ManageAction::ProfileOverridesRequest(load()?).into())?;
        render(&mut popup)?;
        popup.handle_key_event(KeyCode::Char(' ').into())?;
        assert_eq!(popup.draft.as_ref().unwrap().selected_id(), Some(alpha.as_str()));
        popup.handle_key_event(KeyCode::Char(' ').into())?;
        // Binding advances to the next unbound row instead of following the item.
        assert_eq!(popup.draft.as_ref().unwrap().selected_id(), Some(beta.as_str()));
        // No redraw in between: key handling re-syncs the navigator with the new length.
        popup.handle_key_event(KeyCode::Down.into())?;
        let draft = popup.draft.as_ref().unwrap();
        assert_eq!(draft.selected_id(), Some(beta.as_str()));
        assert_eq!(draft.preview_yaml(), Some(beta_yaml.as_str()));

        let Some(view @ Action::SpawnExternalEditor { .. }) =
            popup.handle_key_event(KeyCode::Char('v').into())?
        else {
            panic!("expected a viewer preview");
        };
        let Action::SpawnExternalEditor { editor, filepath } = &view else { unreachable!() };
        assert_eq!(editor, &crate::utils::editor::resolve_viewer());
        assert_ne!(filepath, &beta_file);
        assert_eq!(std::fs::read_to_string(filepath)?, beta_yaml);
        std::fs::write(filepath, "changed in preview")?;
        let path = filepath.clone();
        popup.update(view)?;
        assert!(!path.exists());
        assert_eq!(overrides.load_yaml(&beta)?, beta_yaml);
        assert_eq!(popup.draft.as_ref().unwrap().bindings, std::slice::from_ref(&alpha));

        popup.handle_key_event(KeyCode::Char(' ').into())?;
        assert!(popup.draft.as_ref().unwrap().available.is_empty());
        popup.handle_key_event(KeyEvent::new(KeyCode::Up, KeyModifiers::CONTROL))?;
        assert_eq!(popup.draft.as_ref().unwrap().selected_id(), Some(beta.as_str()));

        popup.handle_key_event(KeyCode::Char(' ').into())?;
        let draft = popup.draft.as_ref().unwrap();
        // Unbinding keeps the cursor row, which now shows the next binding.
        assert_eq!(draft.bindings, std::slice::from_ref(&alpha));
        assert_eq!(draft.selected_id(), Some(alpha.as_str()));
        popup.handle_key_event(KeyCode::Down.into())?;
        let draft = popup.draft.as_ref().unwrap();
        assert_eq!(draft.selected_id(), Some(beta.as_str()));
        assert_eq!(draft.preview_yaml(), Some(beta_yaml.as_str()));
        popup.handle_key_event(KeyCode::Char(' ').into())?;
        popup.handle_key_event(KeyEvent::new(KeyCode::Up, KeyModifiers::CONTROL))?;
        assert!(matches!(
            popup.handle_key_event(KeyCode::Enter.into())?,
            Some(Action::RefreshShortcuts)
        ));
        let completion = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(action) = popup.update(Action::Tick)? {
                    return Ok::<_, anyhow::Error>(action);
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await??;
        assert!(matches!(completion, Action::Unfocus(_)));
        assert!(
            matches!(events.try_recv()?, Action::Manage(ManageAction::ProfileSaved(id)) if id == profile_id)
        );
        let saved = load()?;
        assert_eq!(saved.metadata.overrides, [beta.clone(), alpha.clone()]);
        assert_eq!(saved.metadata.name, metadata.name);
        assert_eq!(saved.metadata.source, metadata.source);
        assert_eq!(
            std::fs::read(
                directory.path().join("profiles").join(&profile_id).join(PROFILE_SOURCE_FILE)
            )?,
            source
        );
        assert!(overrides.delete(&beta).is_err());

        popup.update(ManageAction::ProfileOverridesRequest(load()?).into())?;
        assert_eq!(popup.draft.as_ref().unwrap().bindings, [beta, alpha]);
        Ok(())
    }
}
