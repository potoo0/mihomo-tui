use std::sync::Arc;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Constraint;
use ratatui::style::Stylize;
use ratatui::text::Line;
use rust_i18n::t;
use strum::EnumIter;
use tokio::sync::oneshot;

use super::{PendingUpdate, ProfileComponent, Selection, UpdateResult, poll};
use crate::app::action::{Action, ManageAction};
use crate::app::message::MsgBoxSize;
use crate::components::manage::delete::{DeleteEvent, spawn_deletion};
use crate::shortcut;
use crate::store::manage::applied::AppliedState;
use crate::ui::shortcut::Shortcut;
use crate::ui::symbols::key;

#[derive(Clone, Copy, Debug, PartialEq, Eq, EnumIter)]
pub(super) enum Operation {
    Apply,
    Update,
    Overrides,
    View,
    Add,
    Edit,
    Delete,
}

impl Operation {
    pub fn for_key(key: KeyEvent) -> Option<Self> {
        let operation = match key.code {
            KeyCode::Char('u') => Self::Update,
            KeyCode::Char('o') => Self::Overrides,
            KeyCode::Char('v') => Self::View,
            KeyCode::Enter => Self::Apply,
            KeyCode::Char('a') => Self::Add,
            KeyCode::Char('e') => Self::Edit,
            KeyCode::Char('d') => Self::Delete,
            _ => return None,
        };
        Some(operation)
    }

    pub fn shortcut(self) -> Shortcut {
        match self {
            Self::Update => shortcut!("update", 0),
            Self::Overrides => shortcut!("overrides", 0),
            Self::View => shortcut!("view", 0),
            Self::Apply => Shortcut::key_label(key::ENTER, "shortcuts.apply"),
            Self::Add => shortcut!("add", 0),
            Self::Edit => shortcut!("edit", 0),
            Self::Delete => shortcut!("delete", 0),
        }
    }
}

impl ProfileComponent {
    pub(super) fn run_operation(&mut self, operation: Operation) -> Option<Action> {
        if matches!(operation, Operation::Edit | Operation::Delete) && self.selected_is_updating() {
            let message = t!("profile.wait_for_update").into_owned();
            return Some(Action::Error(("profile.busy", message).into()));
        }

        match operation {
            Operation::Add => Some(ManageAction::ProfileFormRequest(None).into()),
            Operation::Update => {
                self.start_update();
                None
            }
            Operation::Edit => self.request_edit(),
            Operation::Delete => self.request_delete(),
            Operation::Overrides => {
                let profile = Arc::new(self.selected_profile()?.clone());
                Some(ManageAction::ProfileOverridesRequest(profile).into())
            }
            Operation::View | Operation::Apply => {
                let profile = Arc::new(self.selected_profile()?.clone());
                Some(ManageAction::ProfileViewRequest(profile).into())
            }
        }
    }

    fn selected_is_updating(&self) -> bool {
        let Some(update) = &self.pending_update else { return false };
        self.selected_profile().is_some_and(|profile| profile.id == update.profile_id)
    }

    fn request_edit(&self) -> Option<Action> {
        let profile = Arc::new(self.selected_profile()?.clone());
        Some(ManageAction::ProfileFormRequest(Some(profile)).into())
    }

    fn start_update(&mut self) {
        if self.pending_update.is_some() {
            return;
        }
        let Some(profile) = self.selected_profile().cloned() else { return };
        let storage = self.profile_storage.clone();
        let (tx, result) = oneshot::channel();
        self.pending_update = Some(PendingUpdate { profile_id: profile.id.clone(), result });
        tokio::spawn(async move {
            let _ = tx.send(storage.refresh(&profile).await);
        });
    }

    pub(super) fn poll_update(&mut self) {
        let Some(update) = &mut self.pending_update else { return };
        let Some(result) = poll(&mut update.result) else { return };
        let profile_id = std::mem::take(&mut update.profile_id);
        self.pending_update = None;
        if result.is_ok() {
            if let Some(profile) = self.profiles.iter_mut().find(|profile| profile.id == profile_id)
            {
                profile.has_snapshot = true;
            }
            if matches!(&self.applied, AppliedState::Applied { record, .. } if record.profile == profile_id)
            {
                self.refresh_applied();
            }
        }
        self.last_update =
            Some(UpdateResult { profile_id, result: result.map_err(|error| format!("{error:#}")) });
    }

    pub(super) fn clear_last_update(&mut self, id: &str) {
        if self.last_update.as_ref().is_some_and(|update| update.profile_id == id) {
            self.last_update = None;
        }
    }

    fn request_delete(&mut self) -> Option<Action> {
        if self.delete.is_busy() {
            return None;
        }
        let profile = self.selected_profile()?;
        let (id, name) = (profile.id.clone(), profile.metadata.name.clone());
        let body = vec![
            Line::from(t!("ui.confirm_delete", name = name.as_str()).to_string()),
            Line::default(),
            Line::from(t!("profile.delete_scope").dark_gray()),
        ];
        let request = self.delete.request(
            &id,
            "titles.profile_delete",
            body,
            MsgBoxSize::new(Constraint::Max(64), Constraint::Length(10)),
        );
        Some(Action::MsgBox(request))
    }

    pub(super) fn poll_deletion(&mut self) -> Result<Option<Action>> {
        let storage = self.profile_storage.clone();
        let Some(event) = self.delete.tick(move |id| {
            let storage = storage.clone();
            let id = id.to_owned();
            spawn_deletion(move || storage.delete(&id))
        }) else {
            return Ok(None);
        };
        match event {
            DeleteEvent::Cancelled => Ok(None),
            DeleteEvent::Finished { target, result: Ok(()) } => {
                self.clear_last_update(&target);
                self.scan(Selection::Keep);
                Ok(Some(Action::RefreshShortcuts))
            }
            DeleteEvent::Finished { result: Err(error), .. } => {
                self.actions.send(Action::RefreshShortcuts)?;
                Ok(Some(Action::Error(("titles.profile_delete", error).into())))
            }
        }
    }
}
