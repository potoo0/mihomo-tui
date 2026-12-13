use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::prelude::Style;
use ratatui::style::Color;
use ratatui::symbols::line;
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Fill, Paragraph};
use strum::VariantArray;

use super::draft::Draft;
use super::tabs::{EditorTab, push_tab_title};
use crate::ui::layout::{
    TITLE_DECORATION_WIDTH, bottom_title_line_text, ellipsize, popup_area, top_title_line_text,
};
use crate::ui::status::{Status, StatusWidget};

impl Draft {
    pub(super) fn draw_editor(&mut self, frame: &mut Frame, area: Rect) {
        let metadata = &self.metadata;
        let [tabs, body] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
        let mut title = Vec::with_capacity(EditorTab::COUNT * 2 + 1);
        for &tab in EditorTab::VARIANTS {
            push_tab_title(&mut title, rust_i18n::t!(tab.title_key()), tab == self.active_tab);
        }
        frame.render_widget(Paragraph::new(Line::from(title)), tabs);
        let active = self.active_tab.index();
        self.tabs[active].draw(frame, body, metadata);
    }

    pub(super) fn draw(&mut self, frame: &mut Frame, area: Rect) {
        let metadata = &self.metadata;
        let area = popup_area(frame, area, Constraint::Max(100), Constraint::Percentage(90));
        let title = if self.id.is_some() {
            rust_i18n::t!("titles.override_edit", name = metadata.name)
        } else {
            rust_i18n::t!("titles.override_create")
        };
        let style = if self.error.is_none() { Color::LightBlue } else { Color::LightRed };
        let mut block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(style)
            .title(top_title_line_text(title, Style::default()));
        if self.pending_save.is_some() {
            block = block
                .title_top(StatusWidget::new(Status::Saving).line(&self.throbber).right_aligned());
        }
        let content = block.inner(area);
        frame.render_widget(block, area);
        self.draw_editor(frame, content);
        // Drawn after the editor so the summary covers a horizontal scrollbar that a
        // tab may have put on the bottom border. The rounded corners lie outside
        // `content` and stay untouched.
        if let Some(error) = &self.error {
            let summary = error.lines().next().unwrap_or_default();
            let width = usize::from(content.width).saturating_sub(TITLE_DECORATION_WIDTH);
            let border_row = Rect::new(content.x, content.bottom(), content.width, 1);
            frame.render_widget(Fill::new(line::HORIZONTAL).style(style), border_row);
            frame.render_widget(
                bottom_title_line_text(ellipsize(summary, width), style),
                border_row,
            );
        }
    }
}
