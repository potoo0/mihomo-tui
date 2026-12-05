use std::num::NonZeroUsize;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::symbols::line;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState};

use crate::ui::input::KeyOutcome;
use crate::ui::symbols::{arrow, block};

#[derive(Debug, Clone)]
pub struct Scroller {
    step: NonZeroUsize,
    content_length: usize,
    viewport_content_length: usize,

    state: ScrollbarState,
}

impl Default for Scroller {
    fn default() -> Self {
        Self::new(1)
    }
}

impl Scroller {
    pub fn new(step: usize) -> Self {
        Self {
            step: normalize_step(step),
            content_length: 0,
            viewport_content_length: 0,
            state: Default::default(),
        }
    }

    pub fn step(&mut self, step: usize) -> &mut Self {
        self.step = normalize_step(step);
        self
    }

    pub fn position(&mut self, position: usize) -> &mut Self {
        self.state = self.state.position(position);
        self
    }

    pub fn length(&mut self, content_length: usize, viewport_content_length: usize) -> &mut Self {
        self.content_length = content_length;
        self.viewport_content_length = viewport_content_length;
        let max = self.align_up(content_length.saturating_sub(viewport_content_length));
        self.state =
            self.state.content_length(max).viewport_content_length(viewport_content_length);
        // The content may have shrunk (filter, reload) or the viewport grown (resize);
        // either way a stale position must not point past the new end.
        self.position(self.pos().min(max));
        self
    }

    pub fn align_up(&self, value: usize) -> usize {
        let step = self.step.get();
        value.div_ceil(step) * step
    }

    pub fn first(&mut self) {
        self.position(0);
    }

    pub fn last(&mut self) {
        self.position(
            self.align_up(self.content_length.saturating_sub(self.viewport_content_length)),
        );
    }

    pub fn next(&mut self) {
        if let Some(max_pos) = self.content_length.checked_sub(self.viewport_content_length) {
            let pos = self.pos().saturating_add(self.step.get()).min(self.align_up(max_pos));
            self.position(pos);
        }
    }

    pub fn prev(&mut self) {
        self.position(self.pos().saturating_sub(self.step.get()));
    }

    pub fn page_down(&mut self) {
        if let Some(max_pos) = self.content_length.checked_sub(self.viewport_content_length) {
            let pos =
                self.pos().saturating_add(self.viewport_content_length).min(self.align_up(max_pos));
            self.position(pos);
        }
    }

    pub fn page_up(&mut self) {
        self.position(self.pos().saturating_sub(self.viewport_content_length));
    }

    /// Handle scroll key events
    ///
    /// # Arguments
    ///
    /// - `key`: the key event to handle
    ///
    /// # Returns
    ///
    /// - `KeyOutcome::Consumed` if the key was handled
    pub fn handle_key_event(&mut self, key: KeyEvent) -> KeyOutcome {
        match key.code {
            KeyCode::Char('g') => self.first(),
            KeyCode::Char('G') => self.last(),
            KeyCode::Char('j') | KeyCode::Down => self.next(),
            KeyCode::Char('k') | KeyCode::Up => self.prev(),
            KeyCode::PageDown | KeyCode::Char(' ') => self.page_down(),
            KeyCode::PageUp => self.page_up(),
            _ => return KeyOutcome::Ignored,
        }

        KeyOutcome::Consumed
    }

    /// Whether the content exceeds the viewport. Equivalent to the `state.content_length == 0`.
    pub fn is_scrollable(&self) -> bool {
        self.content_length > self.viewport_content_length
    }

    pub fn render(&mut self, frame: &mut Frame, area: Rect) {
        if !self.is_scrollable() {
            return;
        }
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .track_symbol(Some(line::VERTICAL))
            .begin_symbol(Some(arrow::UP))
            .end_symbol(Some(arrow::DOWN));
        frame.render_stateful_widget(scrollbar, area, &mut self.state);
    }

    /// Renders a horizontal scrollbar along the bottom edge of `area`.
    pub fn render_horizontal(&mut self, frame: &mut Frame, area: Rect) {
        if !self.is_scrollable() {
            return;
        }
        let scrollbar = Scrollbar::new(ScrollbarOrientation::HorizontalBottom)
            .track_symbol(Some(line::HORIZONTAL))
            .thumb_symbol(block::HALF_CENTER)
            .begin_symbol(Some(arrow::LEFT))
            .end_symbol(Some(arrow::RIGHT));
        frame.render_stateful_widget(scrollbar, area, &mut self.state);
    }

    #[inline]
    pub fn pos(&self) -> usize {
        self.state.get_position()
    }

    pub fn end_pos(&self) -> usize {
        self.state
            .get_position()
            .saturating_add(self.viewport_content_length)
            .min(self.content_length)
    }

    pub fn content_length(&self) -> usize {
        self.content_length
    }

    pub fn viewport_content_length(&self) -> usize {
        self.viewport_content_length
    }

    pub fn step_value(&self) -> usize {
        self.step.get()
    }
}

/// A zero step would make [`Scroller::align_up`] divide by zero and freeze
/// `next()`/`prev()`; treat it as the smallest possible step instead of
/// panicking on the render path.
fn normalize_step(step: usize) -> NonZeroUsize {
    NonZeroUsize::new(step).unwrap_or(NonZeroUsize::MIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_next() {
        let mut scroll = Scroller::new(2);
        scroll.length(13, 10);

        let expected = vec![(0, 10), (2, 12), (4, 13), (4, 13), (4, 13)];
        for pair in expected.into_iter() {
            assert_eq!((scroll.pos(), scroll.end_pos()), pair);
            scroll.next();
        }
    }

    #[test]
    fn test_zero_len() {
        let mut scroll = Scroller::new(2);
        scroll.length(0, 10);
        assert_eq!((scroll.pos(), scroll.end_pos()), (0, 0));

        scroll.next();
        assert_eq!((scroll.pos(), scroll.end_pos()), (0, 0));
        scroll.prev();
        assert_eq!((scroll.pos(), scroll.end_pos()), (0, 0));

        scroll.first();
        assert_eq!((scroll.pos(), scroll.end_pos()), (0, 0));
        scroll.last();
        assert_eq!((scroll.pos(), scroll.end_pos()), (0, 0));

        scroll.page_down();
        assert_eq!((scroll.pos(), scroll.end_pos()), (0, 0));
        scroll.page_up();
        assert_eq!((scroll.pos(), scroll.end_pos()), (0, 0));
    }

    #[test]
    fn test_scroll() {
        let mut scroll = Scroller::new(2);
        scroll.length(100, 10);
        assert_eq!((scroll.pos(), scroll.end_pos()), (0, 10));

        scroll.next();
        assert_eq!((scroll.pos(), scroll.end_pos()), (2, 12));

        scroll.next();
        assert_eq!((scroll.pos(), scroll.end_pos()), (4, 14));

        scroll.prev();
        assert_eq!((scroll.pos(), scroll.end_pos()), (2, 12));

        scroll.first();
        assert_eq!((scroll.pos(), scroll.end_pos()), (0, 10));

        scroll.prev();
        assert_eq!((scroll.pos(), scroll.end_pos()), (0, 10));

        scroll.last();
        assert_eq!((scroll.pos(), scroll.end_pos()), (90, 100));

        scroll.next();
        assert_eq!((scroll.pos(), scroll.end_pos()), (90, 100));
    }

    #[test]
    fn length_clamps_stale_position() {
        let mut scroll = Scroller::new(1);
        scroll.length(100, 20);
        scroll.last();
        assert_eq!(scroll.pos(), 80);

        // Content shrank below the previous position (e.g. a filter was applied).
        scroll.length(5, 20);
        assert_eq!((scroll.pos(), scroll.end_pos()), (0, 5));

        // The viewport grew past the content (e.g. the terminal was resized).
        scroll.length(100, 20);
        scroll.last();
        scroll.length(100, 150);
        assert_eq!((scroll.pos(), scroll.end_pos()), (0, 100));
    }

    #[test]
    fn zero_step_is_treated_as_one() {
        let mut scroll = Scroller::new(0);
        assert_eq!(scroll.step_value(), 1);

        // `length`/`last`/`next` must not divide by zero.
        scroll.length(10, 5);
        scroll.last();
        assert_eq!(scroll.pos(), 5);
        scroll.first();
        scroll.next();
        assert_eq!(scroll.pos(), 1);

        scroll.step(0);
        assert_eq!(scroll.step_value(), 1);
    }
}
