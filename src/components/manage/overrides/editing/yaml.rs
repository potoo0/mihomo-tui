use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use tempfile::{Builder, NamedTempFile};

use super::tabs::{TabContent, TabContext, TabKeyOutcome, ValidationOutcome};
use crate::app::action::Action;
use crate::components::HORIZ_STEP;
use crate::shortcut;
use crate::store::manage::overrides::OverrideMetadata;
use crate::ui::scrollbar::Scroller;
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::symbols::arrow;
use crate::utils::editor::resolve_editor;

pub(super) struct YamlTab {
    preview: Option<String>,
    external_file: Option<NamedTempFile>,
    rejected_yaml: Option<String>,
    total_lines: usize,
    max_line_width: usize,
    scroller: Scroller,
    horiz_scroller: Scroller,
}

impl Default for YamlTab {
    fn default() -> Self {
        Self {
            preview: None,
            external_file: None,
            rejected_yaml: None,
            total_lines: 0,
            max_line_width: 0,
            scroller: Scroller::default(),
            horiz_scroller: Scroller::new(HORIZ_STEP),
        }
    }
}

impl YamlTab {
    fn clear_external_edit(&mut self) {
        self.external_file = None;
        self.rejected_yaml = None;
        self.refresh_scroll_extents();
        self.reset_scroll();
    }

    fn displayed_yaml(&self) -> &str {
        self.rejected_yaml.as_deref().or(self.preview.as_deref()).unwrap_or_default()
    }

    /// Recomputes the scroll extents from the YAML currently on screen.
    ///
    /// Also runs for rejected YAML before it is parsed: an invalid edit stays
    /// visible, so it has to scroll with its own extents instead of the previous
    /// preview's.
    fn refresh_scroll_extents(&mut self) {
        let yaml = self.displayed_yaml();
        let total_lines = yaml.lines().count();
        let max_line_width = yaml.lines().map(|line| Line::from(line).width()).max().unwrap_or(0);
        self.total_lines = total_lines;
        self.max_line_width = max_line_width;
    }

    fn reset_scroll(&mut self) {
        self.scroller.position(0);
        self.horiz_scroller.position(0);
    }

    fn create_external_file(&mut self, metadata: &OverrideMetadata) -> Result<PathBuf> {
        if self.preview.is_none() {
            self.preview =
                Some(yaml_serde::to_string(metadata).context("Could not serialize override")?);
            self.refresh_scroll_extents();
        }
        let content = self.preview.as_deref().unwrap_or_default();
        let mut file = Builder::new().prefix("mihomo-override-").suffix(".yaml").tempfile()?;
        file.write_all(content.as_bytes()).context("Could not write override YAML")?;
        let path = file.path().to_owned();
        self.external_file = Some(file);
        Ok(path)
    }
}

impl TabContent for YamlTab {
    fn shortcuts(&self) -> Vec<Shortcut> {
        let mut shortcuts = vec![
            Shortcut::new(vec![
                Fragment::key(arrow::LEFT),
                Fragment::sep("/"),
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
                Fragment::sep("/"),
                Fragment::key(arrow::RIGHT),
            ]),
            shortcut!("edit", 0),
        ];
        if self.external_file.is_some() {
            shortcuts.push(Shortcut::key_label("r", "shortcuts.revert"));
        }
        shortcuts
    }

    fn activate(&mut self, metadata: &OverrideMetadata) {
        self.preview = yaml_serde::to_string(metadata).ok();
        self.refresh_scroll_extents();
        self.reset_scroll();
    }

    fn validate(&mut self, _metadata: &OverrideMetadata) -> ValidationOutcome {
        if self.external_file.is_some() {
            ValidationOutcome::Invalid
        } else {
            ValidationOutcome::Valid
        }
    }

    fn handle_key(
        &mut self,
        mut context: TabContext<'_>,
        event: KeyEvent,
    ) -> Result<TabKeyOutcome> {
        if self.scroller.handle_key_event(event).is_consumed() {
            return Ok(TabKeyOutcome::Consumed);
        }
        if event.code == KeyCode::Char('r')
            && event.modifiers == KeyModifiers::NONE
            && self.external_file.is_some()
        {
            self.clear_external_edit();
            context.clear_error();
            return Ok(TabKeyOutcome::Action(Action::RefreshShortcuts));
        }
        if event.modifiers == KeyModifiers::NONE {
            match event.code {
                KeyCode::Left => self.horiz_scroller.prev(),
                KeyCode::Right => self.horiz_scroller.next(),
                KeyCode::Home => self.horiz_scroller.first(),
                KeyCode::End => self.horiz_scroller.last(),
                _ => {}
            }
        }
        if event.code != KeyCode::Char('e') || event.modifiers != KeyModifiers::NONE {
            return Ok(TabKeyOutcome::Ignored);
        }
        let filepath = match &self.external_file {
            Some(file) => file.path().to_owned(),
            None => match self.create_external_file(context.metadata) {
                Ok(path) => path,
                Err(error) => {
                    return Ok(TabKeyOutcome::Action(Action::Error(
                        ("overrides.edit_failed", error).into(),
                    )));
                }
            },
        };
        Ok(TabKeyOutcome::Action(Action::SpawnExternalEditor {
            editor: resolve_editor(),
            filepath,
        }))
    }

    fn finish_external_editor(
        &mut self,
        filepath: &Path,
        mut context: TabContext<'_>,
    ) -> Result<bool> {
        if !self.external_file.as_ref().is_some_and(|file| file.path() == filepath) {
            return Ok(false);
        }
        let content = std::fs::read_to_string(filepath)
            .with_context(|| format!("Could not read {}", filepath.display()))?;
        self.rejected_yaml = Some(content);
        // Rejected YAML is displayed as-is when parsing fails below, so measure it first.
        self.refresh_scroll_extents();
        let content = self.rejected_yaml.as_deref().unwrap_or_default();
        let mut updated: OverrideMetadata =
            yaml_serde::from_str(content).context("Could not parse edited override YAML")?;
        updated.name = updated
            .validated_name()
            .map_err(|_| anyhow::anyhow!(rust_i18n::t!("ui.name_required").into_owned()))?
            .as_str()
            .to_owned();
        *context.metadata = updated;
        self.activate(context.metadata);
        self.clear_external_edit();
        context.clear_error();
        Ok(true)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect, _metadata: &OverrideMetadata) {
        self.horiz_scroller.length(self.max_line_width, usize::from(area.width));
        self.scroller.length(self.total_lines, usize::from(area.height));
        let position = self.scroller.pos();
        let horizontal = u16::try_from(self.horiz_scroller.pos()).unwrap_or(u16::MAX);

        // Only the visible window is converted to lines; `scroll` handles the
        // horizontal offset because the vertical one is applied by the slice.
        let lines = self
            .displayed_yaml()
            .lines()
            .skip(position)
            .take(usize::from(area.height))
            .map(Line::from)
            .collect::<Vec<_>>();
        frame.render_widget(Paragraph::new(lines).scroll((0, horizontal)), area);
        // The tab has no border of its own, so the scrollbars replace the popup's
        // right and bottom borders instead of covering the content. The form draws
        // its error summary over the bottom border afterwards, which hides the
        // horizontal scrollbar while an error is shown.
        self.scroller.render(frame, Rect::new(area.right(), area.y, 1, area.height));
        self.horiz_scroller
            .render_horizontal(frame, Rect::new(area.x, area.bottom(), area.width, 1));
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::store::manage::overrides::OverrideList;

    fn tall_metadata() -> OverrideMetadata {
        OverrideMetadata {
            name: "x".repeat(80),
            rules: OverrideList {
                prepend: (0..20).map(|index| format!("rule-{index}")).collect(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// Many short lines: vertically scrollable without a horizontal scrollbar.
    fn narrow_metadata() -> OverrideMetadata {
        OverrideMetadata {
            name: "x".into(),
            rules: OverrideList {
                prepend: (0..20).map(|index| format!("r{index}")).collect(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn scrolls_and_resets_when_content_changes() -> Result<()> {
        let mut metadata = tall_metadata();
        let mut tab = YamlTab::default();
        tab.activate(&metadata);
        assert!(tab.total_lines > 6);
        assert!(tab.max_line_width > 40);

        // Leave the border row below the tab so the scrollbars land inside the buffer.
        let mut terminal = Terminal::new(TestBackend::new(40, 6))?;
        terminal.draw(|frame| tab.draw(frame, Rect::new(0, 0, 40, 5), &metadata))?;

        let mut error = None;
        let outcome =
            tab.handle_key(TabContext::new(&mut metadata, &mut error), KeyCode::Down.into())?;
        assert!(matches!(outcome, TabKeyOutcome::Consumed));
        assert_eq!(tab.scroller.pos(), 1);

        tab.handle_key(TabContext::new(&mut metadata, &mut error), KeyCode::Right.into())?;
        assert_eq!(tab.horiz_scroller.pos(), HORIZ_STEP);

        tab.activate(&metadata);
        assert_eq!((tab.scroller.pos(), tab.horiz_scroller.pos()), (0, 0));
        Ok(())
    }

    #[test]
    fn rejected_yaml_updates_scroll_extents_even_when_invalid() -> Result<()> {
        let mut metadata = OverrideMetadata { name: "Before".into(), ..Default::default() };
        let mut tab = YamlTab::default();
        tab.activate(&metadata);

        let mut error = None;
        let outcome =
            tab.handle_key(TabContext::new(&mut metadata, &mut error), KeyCode::Char('e').into())?;
        let TabKeyOutcome::Action(Action::SpawnExternalEditor { filepath, .. }) = outcome else {
            panic!("expected an external editor");
        };

        // Unclosed flow sequence: invalid YAML, but long enough to scroll sideways.
        let rejected = format!("name: [{}", "x".repeat(120));
        std::fs::write(&filepath, &rejected)?;
        let result =
            tab.finish_external_editor(&filepath, TabContext::new(&mut metadata, &mut error));
        assert!(result.is_err());
        assert_eq!(tab.max_line_width, rejected.len());
        assert_eq!(tab.total_lines, 1);

        // Leave the border row below the tab so the scrollbars land inside the buffer.
        let mut terminal = Terminal::new(TestBackend::new(40, 6))?;
        terminal.draw(|frame| tab.draw(frame, Rect::new(0, 0, 40, 5), &metadata))?;
        assert!(tab.horiz_scroller.is_scrollable());
        tab.handle_key(TabContext::new(&mut metadata, &mut error), KeyCode::Right.into())?;
        assert_eq!(tab.horiz_scroller.pos(), HORIZ_STEP);
        Ok(())
    }

    #[test]
    fn vertical_scrollbar_replaces_the_right_border() -> Result<()> {
        let metadata = narrow_metadata();
        let mut tab = YamlTab::default();
        tab.activate(&metadata);

        // The tab is rendered inside the popup border, so leave one cell around it.
        let mut terminal = Terminal::new(TestBackend::new(22, 8))?;
        terminal.draw(|frame| tab.draw(frame, Rect::new(1, 1, 20, 6), &metadata))?;
        let buffer = terminal.backend().buffer();
        // The scrollbar occupies the popup's right border instead of a content column.
        assert_eq!(buffer[(21, 1)].symbol(), "↑");
        assert_eq!(buffer[(21, 6)].symbol(), "↓");
        assert_ne!(buffer[(20, 1)].symbol(), "↑");
        Ok(())
    }

    #[test]
    fn horizontal_scrollbar_replaces_the_bottom_border() -> Result<()> {
        let metadata = OverrideMetadata { name: "Before".into(), ..Default::default() };
        let mut tab = YamlTab::default();
        tab.activate(&metadata);
        // The tab is rendered inside the popup border, so leave the border row below it.
        let mut terminal = Terminal::new(TestBackend::new(20, 7))?;
        let content = Rect::new(0, 0, 20, 6);
        terminal.draw(|frame| tab.draw(frame, content, &metadata))?;
        // Not scrollable: the full height is content and the border row stays as is.
        assert_eq!(tab.scroller.viewport_content_length(), 6);
        assert_eq!(terminal.backend().buffer()[(0, 6)].symbol(), " ");

        let rejected = format!("name: {}", "x".repeat(120));
        tab.rejected_yaml = Some(rejected);
        tab.refresh_scroll_extents();
        terminal.draw(|frame| tab.draw(frame, content, &metadata))?;
        // Scrollable: no content row is given up; the scrollbar lands on the border row.
        assert_eq!(tab.scroller.viewport_content_length(), 6);
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(0, 6)].symbol(), "←");
        assert_eq!(buffer[(19, 6)].symbol(), "→");
        assert_ne!(buffer[(0, 5)].symbol(), "←");
        Ok(())
    }
}
