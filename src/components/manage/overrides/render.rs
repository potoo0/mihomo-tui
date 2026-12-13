use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, Paragraph, Wrap};
use rust_i18n::t;

use super::OverrideComponent;
use crate::components::manage::{draw_scan_warning, field_label, path_line};
use crate::ui::layout::ellipsize;

impl OverrideComponent {
    fn draw_list(&mut self, frame: &mut Frame, area: Rect) {
        let highlight = "› ";
        let name_width = usize::from(area.width).saturating_sub(Span::raw(highlight).width());
        self.navigator.length(self.entries.len(), usize::from(area.height));
        if let Some(focused) = self.navigator.focused {
            self.navigator.focus(focused);
        }
        let position = self.navigator.scroller.pos();
        let names = self
            .entries
            .iter()
            .skip(position)
            .take(self.navigator.scroller.end_pos() - position)
            .map(|entry| ellipsize(&entry.name, name_width));
        let list = List::new(names)
            .highlight_symbol(highlight)
            .highlight_style(Style::default().cyan().bold());
        *self.state.selected_mut() =
            self.navigator.focused.map(|index| index.saturating_sub(position));
        frame.render_stateful_widget(list, area, &mut self.state);
    }

    fn draw_details(&self, frame: &mut Frame, area: Rect) {
        let Some(entry) = self.selected_entry() else { return };
        let [name, path, used_by, users_area] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .areas(area);
        let [label, separator] = field_label("ui.name");
        let name_span = entry.name.as_str().cyan().bold();
        frame.render_widget(Line::from(vec![label, separator, name_span]), name);
        frame.render_widget(path_line("ui.path", &entry.path, path.width), path);
        let [label, separator] = field_label("overrides.used_by");
        let mut header = Line::from(vec![label, separator]);
        let users = self.users_of(&entry.id);
        if users.is_empty() {
            if self.bindings_incomplete {
                header.push_span(t!("status.unknown").yellow());
            } else {
                header.push_span(t!("ui.none").dark_gray());
            }
        }
        let users: Vec<_> =
            users.iter().map(|name| Line::from(vec!["- ".into(), name.as_str().into()])).collect();
        frame.render_widget(header, used_by);
        frame.render_widget(Paragraph::new(users).wrap(Wrap { trim: true }), users_area);
    }

    pub(super) fn draw_overrides(&mut self, frame: &mut Frame, area: Rect) {
        let area = draw_scan_warning(frame, area, self.scan_warning.as_deref());
        if self.entries.is_empty() {
            frame.render_widget(
                Paragraph::new(t!("ui.empty").dark_gray()).alignment(Alignment::Center),
                area,
            );
            return;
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
    }
}
