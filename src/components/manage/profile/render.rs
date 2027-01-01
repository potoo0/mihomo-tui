use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, Paragraph, Wrap};
use rust_i18n::t;

use super::{ProfileComponent, field_label, profile_lines, unavailable_override};
use crate::store::manage::applied::AppliedState;
use crate::store::manage::profile::ProfileEntry;
use crate::ui::layout::ellipsize;
use crate::ui::symbols::dot;

#[derive(Clone, Copy)]
enum AppliedIndicator {
    Applied,
    CandidateChanged,
    FileChanged,
}

impl AppliedIndicator {
    fn color(self) -> Color {
        match self {
            Self::Applied => Color::Green,
            Self::CandidateChanged | Self::FileChanged => Color::Yellow,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Applied => "profile.applied.current",
            Self::CandidateChanged => "profile.applied.candidate_changed",
            Self::FileChanged => "profile.applied.file_changed",
        }
    }
}

impl ProfileComponent {
    fn applied_indicator(&self, id: &str) -> Option<AppliedIndicator> {
        match &self.applied {
            AppliedState::Applied { record, candidate_changed } if record.profile == id => {
                Some(if *candidate_changed {
                    AppliedIndicator::CandidateChanged
                } else {
                    AppliedIndicator::Applied
                })
            }
            AppliedState::FileChanged(record) if record.profile == id => {
                Some(AppliedIndicator::FileChanged)
            }
            _ => None,
        }
    }

    fn applied_status(&self, profile: &ProfileEntry) -> Option<Line<'static>> {
        let indicator = self.applied_indicator(&profile.id)?;
        let status = Span::styled(t!(indicator.label()), indicator.color());
        let [label, separator] = field_label("ui.configuration");
        Some(Line::from(vec![label, separator, status]))
    }

    pub(super) fn refresh_override_summary(&mut self) {
        let summary = &mut self.selected_override_summary.spans;
        summary.clear();
        let Some(profile) = self.navigator.focused.and_then(|index| self.profiles.get(index))
        else {
            return;
        };
        summary.extend(field_label("ui.overrides"));
        if profile.metadata.overrides.is_empty() {
            summary.push(Span::raw(t!("ui.none")));
        }
        for (index, id) in profile.metadata.overrides.iter().enumerate() {
            if index > 0 {
                summary.push(Span::raw(" → "));
            }
            if let Some(name) = self.override_names.get(id) {
                summary.push(Span::raw(name.clone()));
            } else {
                summary.extend(unavailable_override(id.clone()));
            }
        }
    }

    pub(super) fn snapshot_status(&self, profile: &ProfileEntry) -> (Line<'static>, Option<&str>) {
        let pending =
            self.pending_update.as_ref().is_some_and(|update| update.profile_id == profile.id);
        let last = self.last_update.as_ref().filter(|update| update.profile_id == profile.id);
        let (status, error) = if pending {
            (Some(t!("status.updating").yellow()), None)
        } else {
            match last.map(|update| &update.result) {
                Some(Err(error)) => {
                    (Some(t!("profile.update.failed").light_red()), Some(error.as_str()))
                }
                Some(Ok(())) => (Some(t!("profile.update.success").green()), None),
                None => (None, None),
            }
        };
        let snapshot = if profile.has_snapshot {
            t!("profile.snapshot.saved")
        } else {
            t!("profile.snapshot.missing")
        };
        let [label, separator] = field_label("profile.field.snapshot");
        let mut line = Line::from(vec![label, separator, Span::raw(snapshot)]);
        if let Some(status) = status {
            line.extend([" · ".dark_gray(), status]);
        }
        (line, error)
    }

    pub(super) fn draw_list(&mut self, frame: &mut Frame, area: Rect) {
        let highlight = "› ";
        let name_width = usize::from(area.width).saturating_sub(Span::raw(highlight).width());
        self.navigator.length(self.profiles.len(), usize::from(area.height));
        if let Some(focused) = self.navigator.focused {
            self.navigator.focus(focused);
        }
        let position = self.navigator.scroller.pos();
        let names = self
            .profiles
            .iter()
            .skip(position)
            .take(self.navigator.scroller.end_pos() - position)
            .map(|profile| match self.applied_indicator(&profile.id) {
                Some(indicator) => Line::from(vec![
                    Span::styled(const_format::concatcp!(dot::BLACK, " "), indicator.color()),
                    Span::raw(ellipsize(&profile.metadata.name, name_width.saturating_sub(2))),
                ]),
                None => Line::raw(ellipsize(&profile.metadata.name, name_width)),
            });
        let list = List::new(names)
            .highlight_symbol(highlight)
            .highlight_style(Style::default().cyan().bold());
        *self.state.selected_mut() =
            self.navigator.focused.map(|index| index.saturating_sub(position));
        frame.render_stateful_widget(list, area, &mut self.state);
    }

    pub(super) fn draw_details(&self, frame: &mut Frame, area: Rect) {
        let Some(profile) = self.selected_profile() else { return };
        let [header, overrides, snapshot, configuration, details] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .areas(area);
        let lines = profile_lines(&profile.metadata, Some(&profile.directory), header.width);
        frame.render_widget(Paragraph::new(lines), header);
        frame.render_widget(&self.selected_override_summary, overrides);

        let (status, error) = self.snapshot_status(profile);
        frame.render_widget(status, snapshot);
        if let Some(status) = self.applied_status(profile) {
            frame.render_widget(status, configuration);
        }
        if let Some(error) = error {
            frame.render_widget(
                Paragraph::new(error).light_red().wrap(Wrap { trim: true }),
                details,
            );
        }
    }
}
