use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::Serialize;
use serde::de::DeserializeOwned;
use strum::VariantArray;
use tempfile::{Builder, NamedTempFile};

use super::{Bucket, TabKeyOutcome};
use crate::app::action::Action;
use crate::shortcut;
use crate::ui::scrollable_navigator::ScrollableNavigator;
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::symbols::arrow;
use crate::utils::editor::resolve_editor;

pub(super) struct ListEditor {
    pub(super) bucket: Bucket,
    pub(super) navigator: ScrollableNavigator,
    pub(super) external_file: Option<ExternalEdit>,
    pub(super) entry_labels: [Option<Vec<String>>; Bucket::VARIANTS.len()],
}

impl Default for ListEditor {
    fn default() -> Self {
        Self {
            bucket: Bucket::default(),
            navigator: ScrollableNavigator { focused: Some(0), ..Default::default() },
            external_file: None,
            entry_labels: Default::default(),
        }
    }
}

pub(super) struct ExternalEdit {
    pub(super) file: NamedTempFile,
    pub(super) bucket: Bucket,
    pub(super) index: Option<usize>,
    pub(super) preview: Option<String>,
}

impl ListEditor {
    /// Re-syncs the scroll extents with the current item count.
    ///
    /// Also runs on key handling before a redraw, because the list can shrink
    /// through an external YAML edit while this tab is not visible.
    fn sync_length(&mut self, len: usize) {
        let viewport = self.navigator.scroller.viewport_content_length();
        self.navigator.length(len, viewport);
    }

    fn reset_selection(&mut self) {
        self.navigator.focused = Some(0);
        self.navigator.scroller.first();
    }

    pub(super) fn invalidate_labels(&mut self, bucket: Bucket) {
        self.entry_labels[bucket as usize] = None;
    }

    pub(super) fn shortcuts(&self) -> Vec<Shortcut> {
        if self.external_file.is_some() {
            return vec![shortcut!("edit", 0), Shortcut::key_label("r", "shortcuts.revert")];
        }
        vec![
            Shortcut::new(vec![
                Fragment::key(arrow::UP),
                Fragment::sep("/"),
                Fragment::key("PgUp").compact("PU"),
                Fragment::sep("/"),
                Fragment::key("g"),
                Fragment::label("shortcuts.nav").compact_sep("/"),
                Fragment::key("G"),
                Fragment::sep("/"),
                Fragment::key("PgDn").compact("PD"),
                Fragment::sep("/"),
                Fragment::key(arrow::DOWN),
            ]),
            Shortcut::new(vec![
                Fragment::key("C-"),
                Fragment::key(arrow::UP),
                Fragment::label("shortcuts.move").compact_sep("/"),
                Fragment::key("C-"),
                Fragment::key(arrow::DOWN),
            ]),
            Shortcut::new(vec![
                Fragment::key(arrow::LEFT),
                Fragment::label("shortcuts.select").compact_sep("/"),
                Fragment::key(arrow::RIGHT),
            ]),
            shortcut!("add", 0),
            shortcut!("edit", 0),
            shortcut!("delete", 0),
        ]
    }

    pub(super) fn handle_key<T: Serialize>(
        &mut self,
        items: &mut Vec<T>,
        template_key: &str,
        event: KeyEvent,
    ) -> TabKeyOutcome {
        // Only an add or a failed serialization needs the localized template.
        let template = || format!("{}\n\n", rust_i18n::t!(template_key));
        self.sync_length(items.len());
        if event.modifiers == KeyModifiers::CONTROL {
            let step = match event.code {
                KeyCode::Up | KeyCode::Char('k') => -1,
                KeyCode::Down | KeyCode::Char('j') => 1,
                _ => return TabKeyOutcome::Ignored,
            };
            let Some(selected) = self.navigator.focused else {
                return TabKeyOutcome::Consumed;
            };
            let next = selected.checked_add_signed(step).filter(|&next| next < items.len());
            if let Some(next) = next
                && next != selected
            {
                items.swap(selected, next);
                self.invalidate_labels(self.bucket);
                self.navigator.focused = Some(next);
            }
            return TabKeyOutcome::Consumed;
        }
        // `G` arrives with SHIFT; only other modifiers are rejected here.
        if event.modifiers != KeyModifiers::NONE && event.modifiers != KeyModifiers::SHIFT {
            return TabKeyOutcome::Ignored;
        }
        match event.code {
            KeyCode::Left | KeyCode::Char('h') => {
                self.bucket = self.bucket.step(-1);
                self.reset_selection();
            }
            KeyCode::Right | KeyCode::Char('l') => {
                self.bucket = self.bucket.step(1);
                self.reset_selection();
            }
            KeyCode::Char('a') => {
                return TabKeyOutcome::Action(self.open_external(None, &template()));
            }
            KeyCode::Char('e') => {
                if let Some(selected) = self.navigator.focused
                    && let Some(item) = items.get(selected)
                {
                    let initial = yaml_serde::to_string(item).unwrap_or_else(|_| template());
                    return TabKeyOutcome::Action(self.open_external(Some(selected), &initial));
                }
            }
            KeyCode::Char('d') => {
                if let Some(selected) = self.navigator.focused
                    && selected < items.len()
                {
                    items.remove(selected);
                    self.invalidate_labels(self.bucket);
                    self.sync_length(items.len());
                }
            }
            _ => {
                // Bucket switching is handled above, so the navigator only sees
                // plain navigation here.
                if !self.navigator.handle_key_event(false, event).is_consumed() {
                    return TabKeyOutcome::Ignored;
                }
            }
        }
        TabKeyOutcome::Consumed
    }

    fn open_external(&mut self, edit_index: Option<usize>, initial: &str) -> Action {
        let result = (|| -> Result<Action> {
            let mut file =
                Builder::new().prefix("mihomo-override-entry-").suffix(".yaml").tempfile()?;
            file.write_all(initial.as_bytes()).context("Could not write override entry")?;
            let mut editor = resolve_editor();
            if edit_index.is_none() {
                position_on_blank_line(&editor.editor, &mut editor.args);
            }
            let action = Action::SpawnExternalEditor { editor, filepath: file.path().to_owned() };
            self.external_file =
                Some(ExternalEdit { file, bucket: self.bucket, index: edit_index, preview: None });
            Ok(action)
        })();
        result.unwrap_or_else(|error| Action::Error(("overrides.edit_failed", error).into()))
    }

    pub(super) fn apply_edit<T: DeserializeOwned>(
        &mut self,
        items: &mut Vec<T>,
        edit_index: Option<usize>,
        content: &str,
    ) -> Result<()> {
        let value =
            yaml_serde::from_str(content).context("Could not parse edited override entry")?;
        if let Some(index) = edit_index {
            if let Some(item) = items.get_mut(index) {
                *item = value;
                self.navigator.focused = Some(index);
            }
        } else {
            items.push(value);
            self.navigator.focused = Some(items.len().saturating_sub(1));
        }
        Ok(())
    }
}

pub(super) fn position_on_blank_line(editor: &str, args: &mut Vec<String>) {
    let name = Path::new(editor).file_name().and_then(|name| name.to_str());
    if matches!(name, Some("vim" | "nvim")) {
        // Open on the last line so Vim won't continue the template comment.
        let index = args.iter().position(|arg| arg == "--").unwrap_or(args.len());
        args.insert(index, "+".to_owned());
    }
}
