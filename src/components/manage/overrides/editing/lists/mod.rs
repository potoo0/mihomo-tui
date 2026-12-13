mod editor;
mod proxies;
mod proxy_groups;
mod render;
mod rules;
#[cfg(test)]
mod tests;

use std::path::Path;

use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use serde::Serialize;
use serde::de::DeserializeOwned;
use strum::VariantArray;

use self::editor::ListEditor;
use super::tabs::{TabContent, TabContext, TabKeyOutcome, ValidationOutcome};
use crate::app::action::Action;
use crate::store::manage::overrides::{OverrideList, OverrideMetadata};
use crate::ui::shortcut::Shortcut;
use crate::utils::editor::resolve_editor;

pub(super) struct ListTab<T> {
    get: fn(&OverrideMetadata) -> &OverrideList<T>,
    get_mut: fn(&mut OverrideMetadata) -> &mut OverrideList<T>,
    /// Locale keys resolved when an entry is added.
    add_template: &'static str,
    delete_template: &'static str,
    editor: ListEditor,
}

impl<T> ListTab<T> {
    fn new(
        get: fn(&OverrideMetadata) -> &OverrideList<T>,
        get_mut: fn(&mut OverrideMetadata) -> &mut OverrideList<T>,
        add_template: &'static str,
        delete_template: &'static str,
    ) -> Self {
        Self { get, get_mut, add_template, delete_template, editor: ListEditor::default() }
    }
}

impl<T: Serialize + DeserializeOwned> TabContent for ListTab<T> {
    fn shortcuts(&self) -> Vec<Shortcut> {
        self.editor.shortcuts()
    }

    fn reload(&mut self, _metadata: &OverrideMetadata) {
        self.editor.entry_labels = Default::default();
    }

    fn validate(&mut self, _metadata: &OverrideMetadata) -> ValidationOutcome {
        if self.editor.external_file.is_some() {
            ValidationOutcome::Invalid
        } else {
            ValidationOutcome::Valid
        }
    }

    fn handle_key(
        &mut self,
        mut context: TabContext<'_>,
        event: KeyEvent,
    ) -> Result<TabKeyOutcome> {
        if let Some(edit) = &self.editor.external_file {
            return Ok(match (event.code, event.modifiers) {
                (KeyCode::Char('e'), KeyModifiers::NONE) => {
                    TabKeyOutcome::Action(Action::SpawnExternalEditor {
                        editor: resolve_editor(),
                        filepath: edit.file.path().to_owned(),
                    })
                }
                (KeyCode::Char('r'), KeyModifiers::NONE) => {
                    self.editor.external_file = None;
                    context.clear_error();
                    TabKeyOutcome::Action(Action::RefreshShortcuts)
                }
                _ => TabKeyOutcome::Ignored,
            });
        }
        let list = (self.get_mut)(context.metadata);
        Ok(match self.editor.bucket {
            Bucket::Prepend => self.editor.handle_key(&mut list.prepend, self.add_template, event),
            Bucket::Append => self.editor.handle_key(&mut list.append, self.add_template, event),
            Bucket::Delete => self.editor.handle_key(&mut list.delete, self.delete_template, event),
        })
    }

    fn finish_external_editor(
        &mut self,
        filepath: &Path,
        mut context: TabContext<'_>,
    ) -> Result<bool> {
        let Some(edit) =
            self.editor.external_file.as_mut().filter(|edit| edit.file.path() == filepath)
        else {
            return Ok(false);
        };
        let (bucket, index) = (edit.bucket, edit.index);
        let content = std::fs::read_to_string(filepath)
            .with_context(|| format!("Could not read {}", filepath.display()))?;
        edit.preview = Some(content.trim().replace('\n', " "));
        ensure!(
            content
                .lines()
                .map(str::trim_start)
                .any(|line| !line.is_empty() && !line.starts_with('#')),
            "{}",
            rust_i18n::t!("overrides.editor.entry_required")
        );
        let list = (self.get_mut)(context.metadata);
        match bucket {
            Bucket::Prepend => self.editor.apply_edit(&mut list.prepend, index, &content)?,
            Bucket::Append => self.editor.apply_edit(&mut list.append, index, &content)?,
            Bucket::Delete => self.editor.apply_edit(&mut list.delete, index, &content)?,
        }
        self.editor.external_file = None;
        self.editor.invalidate_labels(bucket);
        context.clear_error();
        Ok(true)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect, metadata: &OverrideMetadata) {
        let list = (self.get)(metadata);
        match self.editor.bucket {
            Bucket::Prepend => self.editor.draw(frame, area, &list.prepend),
            Bucket::Append => self.editor.draw(frame, area, &list.append),
            Bucket::Delete => self.editor.draw(frame, area, &list.delete),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, VariantArray)]
enum Bucket {
    #[default]
    Prepend,
    Append,
    Delete,
}

impl Bucket {
    fn title_key(self) -> &'static str {
        match self {
            Self::Prepend => "overrides.editor.prepend",
            Self::Append => "overrides.editor.append",
            Self::Delete => "overrides.editor.delete",
        }
    }

    fn step(self, delta: isize) -> Self {
        let index = (self as usize).saturating_add_signed(delta);
        Self::VARIANTS[index.min(Self::VARIANTS.len() - 1)]
    }
}
