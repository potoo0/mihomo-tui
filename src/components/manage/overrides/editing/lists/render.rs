use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph};
use serde::Serialize;
use strum::VariantArray;

use super::super::tabs::push_tab_title;
use super::Bucket;
use super::editor::ListEditor;
use crate::components::manage::WARNING_PREFIX;

impl ListEditor {
    pub(super) fn entry_labels<'a, T: Serialize>(
        cache: &'a mut Option<Vec<String>>,
        entries: &[T],
    ) -> &'a [String] {
        cache.get_or_insert_with(|| {
            entries
                .iter()
                .map(|entry| {
                    let yaml = yaml_serde::to_string(entry).unwrap_or_default();
                    yaml.trim().replace('\n', " ")
                })
                .collect()
        })
    }

    pub(super) fn draw<T: Serialize>(&mut self, frame: &mut Frame, area: Rect, entries: &[T]) {
        let [header, content] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
        self.draw_bucket_header(frame, header, entries.len());
        self.draw_entries(frame, content, entries);
    }

    fn draw_bucket_header(&self, frame: &mut Frame, area: Rect, entry_count: usize) {
        let mut title = Vec::with_capacity(Bucket::VARIANTS.len() * 2 + 2);
        for &bucket in Bucket::VARIANTS {
            push_tab_title(&mut title, rust_i18n::t!(bucket.title_key()), bucket == self.bucket);
        }
        title.push(format!("  ({entry_count})").dark_gray());
        frame.render_widget(Paragraph::new(Line::from(title)), area);
    }

    fn draw_entries<T: Serialize>(&mut self, frame: &mut Frame, area: Rect, entries: &[T]) {
        let draft = self.external_file.as_ref().filter(|edit| edit.bucket == self.bucket).and_then(
            |edit| edit.preview.as_deref().map(|text| (edit.index.unwrap_or(entries.len()), text)),
        );
        let appended_draft =
            draft.filter(|(index, _)| *index == entries.len()).map(|(_, text)| text);
        // An appended draft is an extra row after the entries.
        let content_length = entries.len() + usize::from(appended_draft.is_some());
        self.navigator.length(content_length, usize::from(area.height));
        if let Some(focused) = self.navigator.focused {
            self.navigator.focus(focused);
        }
        // Keep a rejected appended draft visible, since it carries the highlight.
        if let Some((index, _)) = draft
            && index >= self.navigator.scroller.end_pos()
        {
            self.navigator.scroller.last();
        }
        let position = self.navigator.scroller.pos();
        let end = self.navigator.scroller.end_pos();
        let selected = draft.map(|(index, _)| index).or(self.navigator.focused);
        let labels = Self::entry_labels(&mut self.entry_labels[self.bucket as usize], entries);
        let items = labels
            .iter()
            .map(String::as_str)
            .chain(appended_draft)
            .enumerate()
            .skip(position)
            .take(end.saturating_sub(position))
            .map(|(index, label)| {
                if let Some((_, text)) = draft.filter(|(draft_index, _)| *draft_index == index) {
                    return ListItem::new(
                        Line::from(vec![Span::raw(WARNING_PREFIX), Span::raw(text)]).bold(),
                    );
                }
                let prefix = if selected == Some(index) { "› " } else { "- " };
                ListItem::new(Line::from(vec![Span::raw(prefix), Span::raw(label)]))
            });
        // The items are already sliced to the viewport, so the highlight index
        // must be relative to it.
        let mut state = ListState::default()
            .with_selected(selected.map(|index| index.saturating_sub(position)));
        let highlight = if draft.is_some() { Color::LightRed } else { Color::LightCyan };
        let list = List::new(items).highlight_style(highlight);
        frame.render_stateful_widget(list, area, &mut state);
        self.navigator.render(frame, area);
    }
}
