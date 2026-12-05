use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::prelude::{Color, Line, Span, Style};
use ratatui::widgets::{Block, BorderType, Padding, Paragraph, Wrap};

use crate::app::action::Action;
use crate::app::message::{MsgBoxKind, MsgBoxRequest};
use crate::components::{Component, PopupComponent, PopupId};
use crate::ui::layout::{TOP_TITLE_LEFT, TOP_TITLE_RIGHT, popup_area};
use crate::ui::scrollbar::Scroller;
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::symbols::dot;

#[derive(Default)]
pub struct MsgBoxComponent {
    request: Option<MsgBoxRequest>,
    scroller: Scroller,
    wrapped_lines: Option<(u16, usize)>,
}

impl PopupComponent for MsgBoxComponent {
    fn popup_id(&self) -> PopupId {
        PopupId::MsgBox
    }
}

impl Component for MsgBoxComponent {
    fn shortcuts(&self) -> Vec<Shortcut> {
        let Some(request) = &self.request else { return vec![] };
        if request.approve.is_some() {
            vec![
                Shortcut::key_label("y", "shortcuts.confirm"),
                Shortcut::new(vec![
                    Fragment::key("n"),
                    Fragment::sep("/"),
                    Fragment::key("Esc"),
                    Fragment::label("shortcuts.cancel"),
                ]),
            ]
        } else {
            vec![Shortcut::new(vec![
                Fragment::key("q"),
                Fragment::sep("/"),
                Fragment::key("Esc"),
                Fragment::sep("/"),
                Fragment::key("Enter"),
            ])]
        }
    }

    fn handle_key_event(&mut self, key: KeyEvent) -> Result<Option<Action>> {
        let Some(request) = &mut self.request else { return Ok(None) };
        let confirm_mode = request.approve.is_some();
        let (close, confirm) = match (key.code, key.modifiers) {
            (KeyCode::Esc, _) | (KeyCode::Char('q'), _) => (true, false),
            (KeyCode::Enter, _) if !confirm_mode => (true, false),
            (KeyCode::Char('y'), KeyModifiers::NONE) if confirm_mode => (true, true),
            (KeyCode::Char('n'), KeyModifiers::NONE) if confirm_mode => (true, false),
            _ => (false, false),
        };
        if confirm && let Some(approve) = request.approve.take() {
            let _ = approve.try_send(());
        }
        if close {
            self.request = None;
            return Ok(Some(self.close_action()));
        }
        self.scroller.handle_key_event(key);
        Ok(None)
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        if let Action::MsgBox(request) = action {
            self.request = Some(request);
            self.scroller.first();
            self.wrapped_lines = None;
        }
        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let Some(request) = &self.request else { return Ok(()) };
        let area = popup_area(frame, area, request.size.width, request.size.height);

        let (icon, color) = match request.kind {
            MsgBoxKind::Info => (Some(dot::GREEN_LARGE), Color::Green),
            MsgBoxKind::Error => (Some(dot::RED_LARGE), Color::Red),
            MsgBoxKind::Confirm => (None, Color::Reset),
        };
        let mut spans = vec![Span::raw(TOP_TITLE_LEFT)];
        if let Some(icon) = icon {
            spans.push(Span::styled(icon, Style::default().fg(color)));
            spans.push(Span::raw("  "));
        }
        spans.push(Span::raw(rust_i18n::t!(request.title)));
        spans.push(Span::raw(TOP_TITLE_RIGHT));
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Color::LightBlue)
            .title(Line::from(spans))
            .padding(Padding::symmetric(2, 1));
        let body = block.inner(area);
        frame.render_widget(block, area);
        if body.is_empty() {
            return Ok(());
        }

        let paragraph = Paragraph::new(request.body.text()).wrap(Wrap::default());
        // Recount on width changes because paragraph.line_count() wraps the entire body.
        let lines = match self.wrapped_lines {
            Some((width, lines)) if width == body.width => lines,
            _ => {
                let lines = paragraph.line_count(body.width);
                self.wrapped_lines = Some((body.width, lines));
                lines
            }
        };
        let visible = usize::from(body.height);
        // Paragraph::scroll takes a u16 row offset.
        let scrollable_lines = lines.min(visible + usize::from(u16::MAX));
        let position = self.scroller.pos().min(scrollable_lines.saturating_sub(visible));
        self.scroller.length(scrollable_lines, visible).position(position);
        frame.render_widget(
            paragraph.scroll((u16::try_from(position).unwrap_or(u16::MAX), 0)),
            body,
        );

        if scrollable_lines > visible {
            // Put the scrollbar in the existing padding to keep the wrap width constant.
            let scrollbar = Rect::new(body.right(), body.y, 1, body.height);
            self.scroller.render(frame, scrollbar);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::app::message::MsgBoxSize;

    #[test]
    fn scrolls_wrapped_lines_and_updates_range_on_resize() -> Result<()> {
        let content = format!("{}\nlast line", "word ".repeat(30));
        let request = MsgBoxRequest::message(
            MsgBoxKind::Error,
            "titles.error",
            &content,
            MsgBoxSize::percent(100, 100),
        );
        let mut popup = MsgBoxComponent::default();
        popup.update(Action::MsgBox(request)).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(20, 12))?;

        terminal.draw(|frame| popup.draw(frame, frame.area()).unwrap())?;
        let (width, lines) = popup.wrapped_lines.unwrap();
        assert!(lines > popup.scroller.viewport_content_length());
        assert!(popup.handle_key_event(KeyCode::Down.into()).unwrap().is_none());
        assert_eq!(popup.scroller.pos(), 1);
        assert!(popup.handle_key_event(KeyCode::PageDown.into()).unwrap().is_none());
        assert_eq!(popup.scroller.pos(), 1 + popup.scroller.viewport_content_length());
        assert!(popup.handle_key_event(KeyCode::Char('G').into()).unwrap().is_none());
        terminal.draw(|frame| popup.draw(frame, frame.area()).unwrap())?;
        let screen: String =
            terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
        assert!(screen.contains("last line"));

        terminal.backend_mut().resize(20, 16);
        terminal.draw(|frame| popup.draw(frame, frame.area()).unwrap())?;
        assert_eq!(popup.wrapped_lines, Some((width, lines)));
        assert_eq!(popup.scroller.pos(), lines - popup.scroller.viewport_content_length());

        terminal.backend_mut().resize(70, 16);
        terminal.draw(|frame| popup.draw(frame, frame.area()).unwrap())?;
        let (wider, fewer_lines) = popup.wrapped_lines.unwrap();
        assert!(wider > width && fewer_lines < lines);
        assert_eq!(popup.scroller.pos(), 0);

        assert!(matches!(
            popup.handle_key_event(KeyCode::Esc.into()).unwrap(),
            Some(Action::Unfocus(crate::components::FocusTarget::Popup(PopupId::MsgBox)))
        ));
        Ok(())
    }
}
