mod draft;
mod fields;
mod lists;
mod render;
mod tabs;
#[cfg(test)]
mod tests;
mod yaml;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;

use self::draft::Draft;
use self::tabs::{TabKeyOutcome, ValidationOutcome};
use crate::app::action::{Action, ManageAction};
use crate::components::manage::ManagePopupId;
use crate::components::{Component, ComponentContext, PopupComponent, PopupId};
use crate::store::manage::overrides::{OverrideMetadata, OverrideStorage};
use crate::ui::shortcut::Shortcut;

pub struct OverrideFormComponent {
    actions: UnboundedSender<Action>,
    storage: OverrideStorage,
    draft: Option<Draft>,
}

impl OverrideFormComponent {
    pub fn new(ctx: &ComponentContext) -> Self {
        Self {
            actions: ctx.actions.clone(),
            storage: OverrideStorage::for_current_user(),
            draft: None,
        }
    }

    fn open_form(&mut self, id: Option<String>) -> Result<Option<Action>> {
        let metadata = match &id {
            Some(id) => match self.storage.load(id) {
                Ok(metadata) => metadata,
                Err(error) => {
                    self.actions.send(self.close_action())?;
                    return Ok(Some(Action::Error(("overrides.edit_failed", error).into())));
                }
            },
            None => OverrideMetadata::default(),
        };
        self.draft = Some(Draft::new(id, metadata));
        Ok(Some(Action::RefreshShortcuts))
    }

    fn start_save(&mut self) -> Option<Action> {
        let draft = self.draft.as_mut()?;
        let previous = draft.active_tab;
        if draft.validate_tabs() == ValidationOutcome::Invalid {
            return (draft.active_tab != previous).then_some(Action::RefreshShortcuts);
        }
        let metadata = draft.metadata.clone();
        let storage = self.storage.clone();
        let id = draft.id.clone();
        let (tx, rx) = oneshot::channel();
        draft.error = None;
        draft.pending_save = Some(rx);
        tokio::task::spawn_blocking(move || {
            let result = match id {
                Some(id) => storage.update(&id, &metadata).map(|()| id),
                None => storage.create(&metadata),
            };
            let _ = tx.send(result);
        });
        Some(Action::RefreshShortcuts)
    }

    fn poll_save(&mut self) -> Result<Option<Action>> {
        let Some(draft) = &mut self.draft else { return Ok(None) };
        let Some(receiver) = &mut draft.pending_save else { return Ok(None) };
        draft.throbber.calc_next();
        let result = match receiver.try_recv() {
            Ok(result) => result.map_err(|error| {
                format!("{}: {}", rust_i18n::t!("overrides.save_failed"), error.root_cause())
            }),
            Err(oneshot::error::TryRecvError::Closed) => {
                Err(rust_i18n::t!("overrides.save_failed").into_owned())
            }
            Err(oneshot::error::TryRecvError::Empty) => return Ok(None),
        };
        draft.pending_save = None;
        self.finish_save(result)
    }

    fn finish_save(&mut self, result: Result<String, String>) -> Result<Option<Action>> {
        match result {
            Ok(id) => {
                self.actions.send(ManageAction::OverrideSaved(id).into())?;
                Ok(Some(self.close_action()))
            }
            Err(error) => {
                if let Some(draft) = &mut self.draft {
                    draft.error = Some(error);
                }
                Ok(Some(Action::RefreshShortcuts))
            }
        }
    }
}

impl PopupComponent for OverrideFormComponent {
    fn popup_id(&self) -> PopupId {
        PopupId::Manage(ManagePopupId::OverrideForm)
    }
}

impl Component for OverrideFormComponent {
    fn shortcuts(&self) -> Vec<Shortcut> {
        self.draft.as_ref().map_or_else(Vec::new, Draft::shortcuts)
    }

    fn handle_key_event(&mut self, event: KeyEvent) -> Result<Option<Action>> {
        let Some(draft) = self.draft.as_mut().filter(|draft| draft.pending_save.is_none()) else {
            return Ok(None);
        };
        if event.code == KeyCode::Esc && event.modifiers == KeyModifiers::NONE {
            return Ok(Some(self.close_action()));
        }
        Ok(match draft.handle_key(event)? {
            TabKeyOutcome::Action(action) => Some(action),
            TabKeyOutcome::Ignored if event.code == KeyCode::Enter => self.start_save(),
            TabKeyOutcome::Ignored | TabKeyOutcome::Consumed => None,
        })
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::Manage(ManageAction::OverrideFormRequest(id)) => self.open_form(id),
            Action::Tick => self.poll_save(),
            Action::SpawnExternalEditor { filepath, .. } => {
                Ok(self.draft.as_mut().and_then(|draft| draft.finish_external_editor(&filepath)))
            }
            _ => Ok(None),
        }
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        if let Some(draft) = &mut self.draft {
            draft.draw(frame, area);
        }
        Ok(())
    }
}
