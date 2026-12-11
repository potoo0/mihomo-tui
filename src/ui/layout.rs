use std::borrow::Cow;

use const_format::concatcp;
use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Margin, Rect};
use ratatui::style::Style;
use ratatui::symbols::line::{BOTTOM_LEFT, BOTTOM_RIGHT, TOP_LEFT, TOP_RIGHT};
use ratatui::text::{Line, Span};
use ratatui::widgets::Clear;
use unicode_segmentation::UnicodeSegmentation;

pub const TOP_TITLE_LEFT: &str = concatcp!(TOP_RIGHT, " ");
pub const TOP_TITLE_RIGHT: &str = concatcp!(" ", TOP_LEFT);
pub const BOTTOM_TITLE_LEFT: &str = concatcp!(BOTTOM_RIGHT, " ");
pub const BOTTOM_TITLE_RIGHT: &str = concatcp!(" ", BOTTOM_LEFT);

pub fn ellipsize(text: &str, width: usize) -> Cow<'_, str> {
    if Span::raw(text).width() <= width {
        return Cow::Borrowed(text);
    }

    let Some(mut remaining) = width.checked_sub(1) else {
        return Cow::Borrowed("");
    };
    let mut end = 0;
    for (offset, grapheme) in text.grapheme_indices(true) {
        let Some(next) = remaining.checked_sub(Span::raw(grapheme).width()) else {
            break;
        };
        remaining = next;
        end = offset + grapheme.len();
    }
    Cow::Owned(format!("{}…", &text[..end]))
}

fn padded_line(content: Span<'_>) -> Line<'_> {
    Line::from(vec![Span::raw(" "), content, Span::raw(" ")])
}

/// A title wrapped in one space on each side.
pub fn padded_title(title: impl Into<Cow<'static, str>>) -> Line<'static> {
    padded_line(Span::raw(title))
}

/// A styled title wrapped in one space on each side.
pub fn padded_styled_title(
    title: impl Into<Cow<'static, str>>,
    style: impl Into<Style>,
) -> Line<'static> {
    padded_line(Span::styled(title, style.into()))
}

pub fn dashed_title_line<'a, S: Into<Span<'a>>>(title: S, width: u16) -> Line<'a> {
    let total = width as usize;
    let title = title.into();
    let title_len = title.width();

    if total <= title_len {
        return Line::from(title);
    }

    let dash_len = total - title_len;
    let left = dash_len >> 1;
    let right = dash_len - left;

    Line::from(vec![
        Span::raw("-".repeat(left)),
        Span::raw(" "),
        title,
        Span::raw(" "),
        Span::raw("-".repeat(right)),
    ])
}

/// Translates the title key with `rust_i18n::t!` and decorates the result.
pub fn top_title_line<S: Into<Style>>(title_key: &'_ str, title_style: S) -> Line<'_> {
    top_title_line_text(rust_i18n::t!(title_key), title_style)
}

/// Decorates a title that is ready to display.
pub fn top_title_line_text<'a>(
    title: impl Into<Cow<'a, str>>,
    title_style: impl Into<Style>,
) -> Line<'a> {
    Line::from(vec![
        Span::raw(TOP_TITLE_LEFT),
        Span::styled(title, title_style),
        Span::raw(TOP_TITLE_RIGHT),
    ])
}

/// Decorates a title that is ready to display.
pub fn bottom_title_line_text<'a>(
    title: impl Into<Cow<'a, str>>,
    title_style: impl Into<Style>,
) -> Line<'a> {
    Line::from(vec![
        Span::raw(BOTTOM_TITLE_LEFT),
        Span::styled(title, title_style),
        Span::raw(BOTTOM_TITLE_RIGHT),
    ])
}

/// Center and clear the popup, then return the area inside its outer margin.
pub fn popup_area(frame: &mut Frame, area: Rect, width: Constraint, height: Constraint) -> Rect {
    let vertical = Layout::vertical([height]).flex(Flex::Center);
    let horizontal = Layout::horizontal([width]).flex(Flex::Center);
    let [area] = vertical.areas(area);
    let [area] = horizontal.areas(area);
    frame.render_widget(Clear, area);
    area.inner(Margin::new(2, 1))
}

pub fn space_between<'a>(width: u16, left: Span<'a>, right: Span<'a>) -> Line<'a> {
    let space = width.saturating_sub((left.width() + right.width()) as u16);
    Line::from(vec![left, Span::raw(" ".repeat(space as usize)), right])
}

pub fn space_between_many<'a>(width: u16, left: Vec<Span<'a>>, right: Span<'a>) -> Line<'a> {
    let left_width: usize = left.iter().map(|s| s.width()).sum();
    let space = width.saturating_sub((left_width + right.width()) as u16);

    let mut spans = left;
    spans.push(Span::raw(" ".repeat(space as usize)));
    spans.push(right);
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::widgets::{Block, Paragraph};

    use super::*;

    #[test]
    fn popup_clears_its_outer_margin_and_preserves_the_background_outside() {
        let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
        let mut border = Rect::ZERO;
        terminal
            .draw(|frame| {
                let area = frame.area();
                frame.render_widget(Paragraph::new(vec![Line::from("x".repeat(80)); 20]), area);
                border = popup_area(frame, area, Constraint::Max(64), Constraint::Max(15));
                frame.render_widget(Block::bordered(), border);
            })
            .unwrap();

        assert_eq!((border.width, border.height), (60, 13));
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(border.x - 3, border.y)].symbol(), "x");
        assert_eq!(buffer[(border.x - 2, border.y)].symbol(), " ");
        assert_eq!(buffer[(border.x - 1, border.y)].symbol(), " ");
        assert_eq!(buffer[(border.x, border.y - 1)].symbol(), " ");
        assert_eq!(buffer[(border.x, border.y - 2)].symbol(), "x");
        assert_eq!(buffer[(border.right(), border.y)].symbol(), " ");
        assert_eq!(buffer[(border.x, border.bottom())].symbol(), " ");
    }
}
