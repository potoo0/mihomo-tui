use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::widgets::{Block, Borders, Paragraph};
use tempfile::NamedTempFile;

use super::editing::EditingStage;
use super::saving::SavingStage;
use super::{FormContext, Stage, Transition};
use crate::app::action::Action;
use crate::components::manage::profile::{open_yaml_preview, profile_lines};
use crate::shortcut;
use crate::store::manage::profile::{ProfileMetadata, SourceSnapshot};
use crate::ui::scrollbar::Scroller;
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::symbols::{arrow, key};

pub(super) struct PreparedProfile {
    pub(super) metadata: ProfileMetadata,
    pub(super) snapshot: SourceSnapshot,
    pub(super) preview: String,
}

#[derive(Clone)]
pub(super) struct PreviewStage {
    pub(super) profile: Arc<PreparedProfile>,
    total_lines: usize,
    scroller: Scroller,
    horizontal_scroll: u16,
    external_view_file: Option<Arc<NamedTempFile>>,
}

impl PreviewStage {
    pub(super) fn new(profile: Arc<PreparedProfile>) -> Self {
        let total_lines = profile.preview.lines().count();
        Self {
            profile,
            total_lines,
            scroller: Scroller::default(),
            horizontal_scroll: 0,
            external_view_file: None,
        }
    }

    pub(super) fn shortcuts(&self) -> Vec<Shortcut> {
        vec![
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
            ]),
            shortcut!("view", 0),
            Shortcut::key_label(key::ENTER, "shortcuts.save"),
            Shortcut::key_label("Esc", "shortcuts.back"),
        ]
    }

    pub(super) fn handle_key(
        &mut self,
        event: KeyEvent,
        context: &FormContext<'_>,
    ) -> Option<Transition> {
        if self.scroller.handle_key_event(event).is_consumed()
            || event.modifiers != KeyModifiers::NONE
        {
            return None;
        }
        match event.code {
            KeyCode::Enter => {
                return Some(Transition::To(Stage::Saving(SavingStage::start(
                    self.clone(),
                    context.storage,
                    context.target.map(|entry| entry.id.clone()),
                ))));
            }
            KeyCode::Esc => return Some(Transition::To(Stage::Editing(EditingStage::default()))),
            KeyCode::Char('v') => {
                let action = self
                    .open_external_view()
                    .unwrap_or_else(|error| Action::Error(("actions.view_preview", error).into()));
                return Some(Transition::Emit(action));
            }
            KeyCode::Left => self.horizontal_scroll = self.horizontal_scroll.saturating_sub(1),
            KeyCode::Right => self.horizontal_scroll = self.horizontal_scroll.saturating_add(1),
            _ => (),
        }
        None
    }

    fn open_external_view(&mut self) -> Result<Action> {
        let (file, action) = open_yaml_preview("mihomo-profile-", &self.profile.preview)?;
        self.external_view_file = Some(Arc::new(file));
        Ok(action)
    }

    pub(super) fn finish_external_view(&mut self, filepath: &Path) {
        drop(self.external_view_file.take_if(|file| file.path() == filepath));
    }

    pub(super) fn draw(&mut self, frame: &mut Frame, area: Rect) {
        let [header, separator, content] =
            Layout::vertical([Constraint::Length(2), Constraint::Length(1), Constraint::Min(0)])
                .areas(area);
        frame.render_widget(
            Paragraph::new(profile_lines(&self.profile.metadata, None, header.width)),
            header,
        );
        frame.render_widget(
            Block::new().borders(Borders::TOP).border_style(Style::default().dark_gray()),
            separator,
        );
        let viewport_height = usize::from(content.height);
        let total_lines = self.total_lines.min(viewport_height + usize::from(u16::MAX));
        let max_scroll = total_lines.saturating_sub(viewport_height);
        let position = self.scroller.pos().min(max_scroll);
        self.scroller.length(total_lines, viewport_height).position(position);
        let show_scrollbar = max_scroll > 0 && content.width > 1;
        let text_area = Rect { width: content.width - u16::from(show_scrollbar), ..content };
        let vertical_scroll = u16::try_from(position).unwrap_or(u16::MAX);
        frame.render_widget(
            Paragraph::new(self.profile.preview.as_str())
                .scroll((vertical_scroll, self.horizontal_scroll)),
            text_area,
        );
        if show_scrollbar {
            self.scroller.render(frame, content);
        }
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::store::manage::profile::{ProfileSource, ProfileStorage};

    #[test]
    fn preview_scrollbar_reaches_the_last_line_without_scrolling_the_header() {
        let preview = "line0: 0\nline1: 1\nline2: 2\nline3: 3\nline4: 4\nline5: 5\nline6: 6";
        let mut stage = PreviewStage::new(Arc::new(PreparedProfile {
            metadata: ProfileMetadata {
                name: "Example".into(),
                source: ProfileSource::Url { url: "https://example.com/profile".into() },
                overrides: Vec::new(),
            },
            snapshot: SourceSnapshot::try_from(preview.as_bytes().to_vec()).unwrap(),
            preview: preview.into(),
        }));
        let mut terminal = Terminal::new(TestBackend::new(24, 7)).unwrap();
        terminal.draw(|frame| stage.draw(frame, frame.area())).unwrap();
        assert_eq!(terminal.backend().buffer()[(23, 3)].symbol(), arrow::UP);

        let storage = ProfileStorage::new(Default::default());
        let context = FormContext { config_dir: Path::new("."), storage: &storage, target: None };
        stage.handle_key(KeyEvent::from(KeyCode::PageDown), &context);
        terminal.draw(|frame| stage.draw(frame, frame.area())).unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(0, 0)].symbol(), "N");
        assert_eq!(buffer[(4, 6)].symbol(), "6");
    }
}
