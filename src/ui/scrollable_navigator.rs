use std::rc::Rc;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;

use crate::ui::input::KeyOutcome;
use crate::ui::scrollbar::Scroller;

#[derive(Debug, Default, Clone)]
pub struct ScrollableNavigator {
    pub focused: Option<usize>,
    pub scroller: Scroller,
}

impl ScrollableNavigator {
    pub fn new(scroll_step: usize) -> Self {
        Self { focused: None, scroller: Scroller::new(scroll_step) }
    }

    pub fn step(&mut self, step: usize) -> &mut Self {
        self.scroller.step(step);
        self
    }

    pub fn length(&mut self, content_length: usize, viewport_content_length: usize) -> &mut Self {
        self.scroller.length(content_length, viewport_content_length);
        if let Some(focused) = self.focused
            && focused >= content_length
        {
            self.focused = content_length.checked_sub(1);
        }
        // The viewport may have shrunk (e.g. the terminal was resized); keep the
        // focused item visible so selection and scroll position cannot disagree.
        if let Some(focused) = self.focused {
            self.focus(focused);
        }
        self
    }

    /// Iterate over visible items, returning (item, is_focused, area)
    ///
    /// # Arguments
    ///
    /// - `records`: items to iterate (typically already sliced if needed)
    /// - `height`: height of each item
    /// - `col_areas`: pre-calculated column areas
    ///
    /// # Returns
    ///
    /// - Iterator over (item, is_focused, area)
    pub fn iter_layout<'a, T>(
        &self,
        records: &'a [T],
        height: u16,
        col_areas: Rc<[Rect]>,
    ) -> impl Iterator<Item = (&'a T, bool, Rect)> {
        let cols = col_areas.len();
        records.iter().enumerate().map(move |(idx, child)| {
            let row = (idx / cols) as u16;
            let col = idx % cols;

            // Calculate card area
            let mut rect = col_areas[col];
            rect.y += row * height;
            rect.height = height;

            let focused = {
                let idx = self.scroller.pos() + idx;
                self.focused.is_some_and(|v| v == idx)
            };
            (child, focused, rect)
        })
    }

    /// Ensure there is at least one focusable item
    ///
    /// # Returns
    ///
    /// - `true` if there is at least one focusable item, `false` otherwise
    pub fn ensure_focusable(&mut self) -> bool {
        if self.scroller.content_length() == 0 {
            self.focused = None;
            false
        } else {
            true
        }
    }

    /// Focus and scroll to the item at the given index
    pub fn focus(&mut self, idx: usize) {
        if !self.ensure_focusable() || idx >= self.scroller.content_length() {
            return;
        }
        self.focused = Some(idx);
        while idx < self.scroller.pos() {
            self.scroller.prev();
        }
        while idx >= self.scroller.end_pos() {
            self.scroller.next();
        }
    }

    pub fn first(&mut self) {
        if !self.ensure_focusable() {
            return;
        }
        self.focused = Some(0);
        self.scroller.first();
    }

    pub fn last(&mut self) {
        if !self.ensure_focusable() {
            return;
        }
        self.focused = Some(self.scroller.content_length().saturating_sub(1));
        self.scroller.last();
    }

    pub fn next(&mut self, step: usize) {
        if !self.ensure_focusable() {
            return;
        }
        match self.focused {
            None => self.focused = Some(self.scroller.pos()),
            Some(focused) => {
                let focused = focused
                    .saturating_add(step)
                    .min(self.scroller.content_length().saturating_sub(1));
                self.focused = Some(focused);
                if focused >= self.scroller.end_pos() {
                    self.scroller.next();
                }
            }
        }
    }

    pub fn prev(&mut self, step: usize) {
        if !self.ensure_focusable() {
            return;
        }
        match self.focused {
            None => self.focused = Some(self.scroller.end_pos() - 1),
            Some(focused) => {
                let focused = focused.saturating_sub(step);
                self.focused = Some(focused);
                if focused < self.scroller.pos() {
                    self.scroller.prev();
                }
            }
        }
    }

    pub fn page_down(&mut self) {
        if !self.ensure_focusable() {
            return;
        }
        match self.focused {
            None => self.focused = Some(self.scroller.pos()),
            Some(focused) => {
                self.focused = Some(
                    focused
                        .saturating_add(self.scroller.viewport_content_length())
                        .min(self.scroller.content_length().saturating_sub(1)),
                );
                self.scroller.page_down();
            }
        }
    }

    pub fn page_up(&mut self) {
        if self.scroller.content_length() == 0 {
            self.focused = None;
            return;
        }
        match self.focused {
            None => self.focused = Some(self.scroller.end_pos() - 1),
            Some(focused) => {
                self.focused = Some(
                    focused
                        .saturating_sub(self.scroller.viewport_content_length())
                        .min(self.scroller.content_length().saturating_sub(1)),
                );
                self.scroller.page_up();
            }
        }
    }

    /// Handle key events
    ///
    /// # Arguments
    ///
    /// - `horizontal`: whether horizontal navigation is enabled
    /// - `key`: the key event to handle
    ///
    /// # Returns
    ///
    /// - `KeyOutcome::Consumed` if the key was handled
    pub fn handle_key_event(&mut self, horizontal: bool, key: KeyEvent) -> KeyOutcome {
        match key.code {
            KeyCode::Char('g') => self.first(),
            KeyCode::Char('G') => self.last(),
            KeyCode::Char('j') | KeyCode::Down => self.next(self.scroller.step_value()),
            KeyCode::Char('k') | KeyCode::Up => self.prev(self.scroller.step_value()),
            KeyCode::Char('h') | KeyCode::Left if horizontal => self.prev(1),
            KeyCode::Char('l') | KeyCode::Right if horizontal => self.next(1),
            KeyCode::PageDown | KeyCode::Char(' ') => self.page_down(),
            KeyCode::PageUp => self.page_up(),
            _ => return KeyOutcome::Ignored,
        }

        KeyOutcome::Consumed
    }

    #[inline]
    pub fn render(&mut self, frame: &mut Frame, area: Rect) {
        self.scroller.render(frame, area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_zero() {
        let mut navigator = ScrollableNavigator::new(2);
        navigator.last();
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (0, 0));
        assert_eq!(navigator.focused, None);
    }

    #[test]
    fn length_keeps_focused_visible_after_viewport_shrinks() {
        // Large terminal: 60 rows, 36 visible; jump to the last row.
        let mut navigator = ScrollableNavigator::new(1);
        navigator.length(60, 36);
        navigator.last();
        assert_eq!(navigator.focused, Some(59));
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (24, 60));

        // Terminal resized smaller: 11 visible rows.
        navigator.length(60, 11);
        assert_eq!(navigator.focused, Some(59));
        assert!(
            (navigator.scroller.pos()..navigator.scroller.end_pos()).contains(&59),
            "focused must stay inside the visible window, got pos={} end={}",
            navigator.scroller.pos(),
            navigator.scroller.end_pos()
        );

        // Growing the viewport back must not lose the focused row either.
        navigator.length(60, 36);
        assert_eq!(navigator.focused, Some(59));
        assert!((navigator.scroller.pos()..navigator.scroller.end_pos()).contains(&59));
    }

    #[test]
    fn length_keeps_focused_visible_after_content_shrinks() {
        let mut navigator = ScrollableNavigator::new(1);
        navigator.length(100, 20);
        navigator.last();
        assert_eq!(navigator.focused, Some(99));

        // A filter shrank the view below the previous focus.
        navigator.length(5, 20);
        assert_eq!(navigator.focused, Some(4));
        assert_eq!(navigator.scroller.pos(), 0);
    }

    #[test]
    fn test_page_up() {
        let mut navigator = ScrollableNavigator::new(2);
        navigator.scroller.length(20, 4);
        navigator.last();
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (16, 20));
        assert_eq!(navigator.focused, Some(19));

        // should init to last
        navigator.focused = None;
        navigator.page_up();
        assert_eq!(navigator.focused, Some(19));
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (16, 20));

        navigator.page_up();
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (12, 16));
        assert_eq!(navigator.focused, Some(15));
        navigator.page_up();
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (8, 12));
        assert_eq!(navigator.focused, Some(11));

        navigator.prev(1);
        navigator.page_up();
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (4, 8));
        assert_eq!(navigator.focused, Some(6));
    }

    #[test]
    fn test_page_down() {
        let mut navigator = ScrollableNavigator::new(2);
        navigator.scroller.length(20, 4);

        // should init to first
        navigator.focused = None;
        navigator.page_down();
        assert_eq!(navigator.focused, Some(0));

        navigator.page_down();
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (4, 8));
        assert_eq!(navigator.focused, Some(4));
        navigator.page_down();
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (8, 12));
        assert_eq!(navigator.focused, Some(8));

        navigator.next(1);
        navigator.page_down();
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (12, 16));
        assert_eq!(navigator.focused, Some(13));
    }

    #[test]
    fn test_goto() {
        let mut navigator = ScrollableNavigator::new(2);
        navigator.scroller.length(20, 4);

        // go to last
        navigator.last();
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (16, 20));
        assert_eq!(navigator.focused, Some(19));

        // go to first
        navigator.first();
        assert_eq!(navigator.focused, Some(0));
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (0, 4));
    }

    #[test]
    fn test_prev() {
        let mut navigator = ScrollableNavigator::new(2);
        navigator.scroller.length(20, 4);
        navigator.last();
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (16, 20));
        assert_eq!(navigator.focused, Some(19));

        // should init to last
        navigator.focused = None;
        navigator.prev(1);
        assert_eq!(navigator.focused, Some(19));
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (16, 20));

        // go to prev
        navigator.prev(2);
        assert_eq!(navigator.focused, Some(17));
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (16, 20));
        navigator.prev(2);
        assert_eq!(navigator.focused, Some(15));
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (14, 18));
        navigator.prev(1);
        assert_eq!(navigator.focused, Some(14));
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (14, 18));
    }

    #[test]
    fn test_next() {
        let mut navigator = ScrollableNavigator::new(2);
        navigator.scroller.length(20, 4);
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (0, 4));
        assert_eq!(navigator.focused, None);

        // go to next
        navigator.next(1);
        assert_eq!(navigator.focused, Some(0));
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (0, 4));
        navigator.next(2);
        assert_eq!(navigator.focused, Some(2));
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (0, 4));

        // go to next, should scroll
        navigator.next(2);
        assert_eq!(navigator.focused, Some(4));
        assert_eq!((navigator.scroller.pos(), navigator.scroller.end_pos()), (2, 6));

        // should init focused to first
        navigator.focused = None;
        navigator.next(2);
        assert_eq!(navigator.focused, Some(2));
    }
}
