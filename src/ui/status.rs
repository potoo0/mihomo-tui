use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::symbols::line::HORIZONTAL;
use ratatui::text::{Line, Span};
use ratatui::widgets::{StatefulWidget, Widget};
use throbber_widgets_tui::{BLACK_CIRCLE, CANADIAN, Throbber, ThrobberState, WhichUse};

use crate::ui::symbols::PAUSE;

#[derive(Clone, Copy)]
pub enum Status {
    Loading,
    Updating,
    Testing,
    Querying,
    Capture,
    Live,
    Paused,
}

impl Status {
    fn key(self) -> &'static str {
        match self {
            Self::Loading => "status.loading",
            Self::Updating => "status.updating",
            Self::Testing => "status.testing",
            Self::Querying => "status.querying",
            Self::Capture => "status.capture",
            Self::Live => "status.live",
            Self::Paused => "status.paused",
        }
    }

    fn style(self) -> Style {
        let style = Style::default().bold();
        match self {
            Self::Loading | Self::Updating | Self::Testing | Self::Querying => {
                style.fg(Color::White).bg(Color::Green)
            }
            Self::Capture => style.fg(Color::White).bg(Color::Blue),
            Self::Live => style.bg(Color::Green),
            Self::Paused => style.bg(Color::Red),
        }
    }

    fn symbol(self, state: &ThrobberState) -> Span<'static> {
        match self {
            Self::Capture => Throbber::default()
                .throbber_set(CANADIAN)
                .use_type(WhichUse::Full)
                .to_symbol_span(state),
            Self::Paused => Span::raw(const_format::concatcp!(PAUSE, " ")),
            Self::Testing => Throbber::default().throbber_set(BLACK_CIRCLE).to_symbol_span(state),
            Self::Loading | Self::Updating | Self::Querying | Self::Live => {
                Throbber::default().to_symbol_span(state)
            }
        }
    }

    fn spans(self, state: &ThrobberState) -> [Span<'static>; 2] {
        let style = self.style();
        [self.symbol(state).patch_style(style), Span::styled(rust_i18n::t!(self.key()), style)]
    }
}

pub struct StatusWidget(Status);

impl StatusWidget {
    pub fn new(status: Status) -> Self {
        Self(status)
    }

    pub fn line(self, state: &ThrobberState) -> Line<'static> {
        self.0.spans(state).into_iter().collect()
    }
}

/// Right-aligned status indicators for a bordered title row.
pub struct StatusLine(Line<'static>);

impl<'a, I, T> From<I> for StatusLine
where
    I: IntoIterator<Item = T>,
    T: Into<Option<(Status, Option<&'a ThrobberState>)>>,
{
    fn from(statuses: I) -> Self {
        let default_state = ThrobberState::default();
        let mut line = Line::default();
        for (status, state) in statuses.into_iter().filter_map(Into::into) {
            if !line.spans.is_empty() {
                line.spans.push(Span::raw(HORIZONTAL));
            }
            line.spans.extend(status.spans(state.unwrap_or(&default_state)));
        }
        Self(line)
    }
}

impl Widget for StatusLine {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = Rect { width: area.width.saturating_sub(1), ..area };
        self.0.right_aligned().render(area, buf);
    }
}

impl StatefulWidget for StatusWidget {
    type State = ThrobberState;

    fn render(self, area: Rect, buf: &mut Buffer, state: &mut Self::State) {
        StatusLine(self.line(state)).render(area, buf);
    }
}
