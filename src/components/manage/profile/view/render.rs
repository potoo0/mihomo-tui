use anyhow::Result;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Paragraph};
use strum::VariantArray as _;
use throbber_widgets_tui::Throbber;

use super::{Notice, ProfileViewComponent, Stage, View};
use crate::components::manage::notice_line;
use crate::mihomo::ApplyStep;
use crate::ui::layout::{
    TITLE_DECORATION_WIDTH, bottom_title_line_text, ellipsize, popup_area, top_title_line_text,
};
use crate::ui::status::{Status, StatusWidget};

impl View {
    fn progress_line(&self, width: usize) -> Option<Line<'static>> {
        let fallback_step = match (&self.stage, &self.notice) {
            (Stage::Preparing(_) | Stage::Checking(_), _) => {
                return Some(StatusWidget::new(Status::Loading).line(&self.throbber));
            }
            (Stage::Applying { step, .. }, _) | (Stage::Ready, Some(Notice::ApplyFailed(step))) => {
                *step
            }
            (Stage::Ready, Some(Notice::Applied(step))) => *step,
            (Stage::Ready, _) => return None,
        };
        let mut line = Line::from(" ");
        for &step in ApplyStep::VARIANTS {
            if step != ApplyStep::Validate {
                line.spans.push(Span::styled(" → ", Color::DarkGray));
            }
            line.spans.extend(self.step_spans(step));
        }
        line.spans.push(Span::raw(" "));
        if line.width() > width {
            return Some(Line::from(self.step_spans(fallback_step).to_vec()));
        }
        Some(line)
    }

    fn step_spans(&self, step: ApplyStep) -> [Span<'static>; 2] {
        let label = match step {
            ApplyStep::Validate => "profile.view.step.validate",
            ApplyStep::Write => "profile.view.step.write",
            ApplyStep::Reload => "profile.view.step.reload",
        };
        let (marker, color) = match (&self.stage, &self.notice) {
            (Stage::Applying { step: current, .. }, _) if step == *current => {
                (Throbber::default().to_symbol_span(&self.throbber), Color::Cyan)
            }
            (Stage::Ready, Some(Notice::ApplyFailed(current))) if step == *current => {
                (Span::raw("× "), Color::LightRed)
            }
            (Stage::Applying { step: current, .. }, _)
            | (Stage::Ready, Some(Notice::ApplyFailed(current) | Notice::Applied(current)))
                if step > *current =>
            {
                (Span::raw(""), Color::DarkGray)
            }
            _ => (Span::raw("✓ "), Color::Green),
        };
        [marker.patch_style(color), Span::styled(rust_i18n::t!(label), color)]
    }

    pub(super) fn draw_candidate(&mut self, frame: &mut Frame, area: Rect) {
        let Some(candidate) = &self.candidate else { return };
        let area = if candidate.unprotected_api {
            let [warning, body] =
                Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
            frame
                .render_widget(notice_line(rust_i18n::t!("profile.view.unprotected_api")), warning);
            body
        } else {
            area
        };
        let height = usize::from(area.height);
        let position = self.scroller.pos().min(candidate.total_lines.saturating_sub(height));
        self.scroller.length(candidate.total_lines, height).position(position);
        let scrollbar = candidate.total_lines > height && area.width > 1;
        let content = Rect { width: area.width - u16::from(scrollbar), ..area };
        let max_horizontal = candidate.max_width.saturating_sub(usize::from(content.width));
        self.horizontal_scroll =
            self.horizontal_scroll.min(u16::try_from(max_horizontal).unwrap_or(u16::MAX));

        let lines: Vec<_> =
            candidate.yaml.lines().skip(position).take(height).map(Line::from).collect();
        frame.render_widget(
            Paragraph::new(Text::from(lines)).scroll((0, self.horizontal_scroll)),
            content,
        );
        if scrollbar {
            self.scroller.render(frame, area);
        }
    }
}

impl ProfileViewComponent {
    pub(super) fn draw_preview(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let Some(view) = &mut self.view else { return Ok(()) };
        let area = popup_area(frame, area, Constraint::Percentage(80), Constraint::Percentage(75));
        let title = rust_i18n::t!("titles.profile_view", name = view.name);
        let border = if matches!(view.notice, Some(Notice::ApplyFailed(_))) {
            Color::LightRed
        } else {
            Color::LightBlue
        };
        let mut block = Block::bordered().border_type(BorderType::Rounded).border_style(border);
        let width = usize::from(block.inner(area).width);
        let progress = view.progress_line(width);
        let title_width = width.saturating_sub(
            progress.as_ref().map_or(0, |line| line.width() + 1) + TITLE_DECORATION_WIDTH,
        );
        if title_width > 0 {
            block =
                block.title(top_title_line_text(ellipsize(&title, title_width), Style::default()));
        }
        if let Some(progress) = progress {
            block = block.title_top(progress.right_aligned());
        }
        let message = match &view.notice {
            Some(Notice::Changed) => Some(rust_i18n::t!("profile.view.candidate_changed")),
            Some(Notice::Applied(_)) => Some(rust_i18n::t!("profile.view.applied")),
            Some(Notice::Unchanged) => Some(rust_i18n::t!("profile.view.unchanged")),
            Some(Notice::ApplyFailed(_)) | None => None,
        };
        if let Some(message) = message {
            let width = width.saturating_sub(TITLE_DECORATION_WIDTH);
            block = block.title_bottom(bottom_title_line_text(
                ellipsize(&message, width).into_owned(),
                Color::Yellow,
            ));
        }
        let content = block.inner(area);
        frame.render_widget(block, area);
        view.draw_candidate(frame, content);
        Ok(())
    }
}
