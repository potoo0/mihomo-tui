use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Constraint;
use ratatui::text::Line;
use rust_i18n::t;
use strum::EnumIter;

use super::{OverrideComponent, Selection};
use crate::app::action::{Action, ManageAction};
use crate::app::message::MsgBoxSize;
use crate::components::manage::delete::{DeleteEvent, spawn_deletion};
use crate::shortcut;
use crate::ui::shortcut::Shortcut;

#[derive(Clone, Copy, Debug, PartialEq, Eq, EnumIter)]
pub(super) enum Operation {
    Add,
    Edit,
    Delete,
}

impl Operation {
    pub fn for_key(key: KeyEvent) -> Option<Self> {
        let operation = match key.code {
            KeyCode::Char('a') => Self::Add,
            KeyCode::Char('e') => Self::Edit,
            KeyCode::Char('d') => Self::Delete,
            _ => return None,
        };
        Some(operation)
    }

    pub fn shortcut(self) -> Shortcut {
        match self {
            Self::Add => shortcut!("add", 0),
            Self::Edit => shortcut!("edit", 0),
            Self::Delete => shortcut!("delete", 0),
        }
    }
}

impl OverrideComponent {
    pub(super) fn run_operation(&mut self, operation: Operation) -> Option<Action> {
        match operation {
            Operation::Add => Some(ManageAction::OverrideFormRequest(None).into()),
            Operation::Edit => self
                .selected_id()
                .map(|id| ManageAction::OverrideFormRequest(Some(id.to_owned())).into()),
            Operation::Delete => self.request_delete(),
        }
    }

    fn request_delete(&mut self) -> Option<Action> {
        if self.delete.is_busy() {
            return None;
        }
        let entry = self.selected_entry()?;
        let users = self.users_of(&entry.id);
        if !users.is_empty() {
            let message = format!("{}: {}", t!("overrides.used_by"), users.join(", "));
            return Some(Action::Error(("overrides.in_use", message).into()));
        }
        let body =
            vec![Line::from(t!("ui.confirm_delete", name = entry.name.as_str()).to_string())];
        let id = entry.id.clone();
        let request = self.delete.request(
            &id,
            "titles.override_delete",
            body,
            MsgBoxSize::new(Constraint::Max(64), Constraint::Length(10)),
        );
        Some(Action::MsgBox(request))
    }

    pub(super) fn poll_deletion(&mut self) -> Result<Option<Action>> {
        let storage = self.override_storage.clone();
        let Some(event) = self.delete.tick(move |id| {
            let storage = storage.clone();
            let id = id.to_owned();
            spawn_deletion(move || storage.delete(&id))
        }) else {
            return Ok(None);
        };
        match event {
            DeleteEvent::Cancelled => Ok(None),
            DeleteEvent::Finished { result: Ok(()), .. } => {
                self.scan(Selection::Keep);
                Ok(Some(Action::RefreshShortcuts))
            }
            DeleteEvent::Finished { result: Err(error), .. } => {
                self.actions.send(Action::RefreshShortcuts)?;
                Ok(Some(Action::Error(("overrides.operation_failed", error).into())))
            }
        }
    }
}
