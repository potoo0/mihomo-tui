mod candidate;
mod render;
#[cfg(test)]
mod tests;

use std::mem::{Discriminant, discriminant};
use std::sync::Arc;

use anyhow::{Result, anyhow};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use throbber_widgets_tui::ThrobberState;
use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::{mpsc, oneshot};

use self::candidate::Candidate;
pub use self::candidate::current_digest;
#[cfg(test)]
pub(super) use self::tests::preview_yaml;
use super::super::applied::{AppliedProfile, ApplyDecision};
use super::super::trust::confirm_mihomo_trust;
use super::poll;
use crate::app::action::{Action, ManageAction};
use crate::components::manage::ManagePopupId;
use crate::components::{Component, ComponentContext, PopupComponent, PopupId};
use crate::config::MihomoApiConfig;
use crate::mihomo::{
    ApplyEvent, ApplyProfile, ApplyStep, BackendError, CoreManager, ProfileApplier,
};
use crate::shortcut;
use crate::store::manage::profile::{ProfileEntry, ProfileStorage};
use crate::ui::scrollbar::Scroller;
use crate::ui::shortcut::{Fragment, Shortcut};
use crate::ui::symbols::{arrow, key};

pub struct ProfileViewComponent {
    // Configuration and shared handles.
    actions: mpsc::UnboundedSender<Action>,
    applier: Option<Arc<dyn ProfileApplier>>,
    api: MihomoApiConfig,

    // Candidate generation and the record of the written Apply.
    profile_storage: ProfileStorage,
    applied_profile: AppliedProfile,

    view: Option<View>,
}

struct View {
    id: String,
    name: String,
    candidate: Option<Candidate>,
    stage: Stage,
    notice: Option<Notice>,
    scroller: Scroller,
    horizontal_scroll: u16,
    throbber: ThrobberState,
}

type CandidateReceiver = oneshot::Receiver<Result<Candidate>>;

enum Stage {
    Preparing(CandidateReceiver),
    Checking(CandidateReceiver),
    Ready,
    Applying { events: mpsc::UnboundedReceiver<ApplyEvent>, step: ApplyStep },
}

enum Notice {
    Changed,
    Applied(ApplyStep),
    ApplyFailed(ApplyStep),
    Unchanged,
}

impl View {
    fn can_scroll(&self) -> bool {
        self.candidate.is_some() && matches!(self.stage, Stage::Ready | Stage::Applying { .. })
    }

    fn set_candidate(&mut self, candidate: Candidate) {
        self.candidate = Some(candidate);
        self.scroller = Scroller::default();
        self.horizontal_scroll = 0;
    }
}

impl ProfileViewComponent {
    pub fn new(ctx: &ComponentContext) -> Self {
        Self {
            actions: ctx.actions.clone(),
            applier: CoreManager::new(&ctx.config).map(CoreManager::into_applier),
            api: ctx.config.mihomo.clone(),
            profile_storage: ProfileStorage::for_current_user(),
            applied_profile: AppliedProfile::new(&ctx.config),
            view: None,
        }
    }

    fn stage(&self) -> Option<Discriminant<Stage>> {
        self.view.as_ref().map(|view| discriminant(&view.stage))
    }

    fn open_preview(&mut self, profile: &ProfileEntry) {
        let id = profile.id.clone();
        let receiver = load_candidate(self.profile_storage.clone(), id.clone(), self.api.clone());
        self.view = Some(View {
            id,
            name: profile.metadata.name.clone(),
            candidate: None,
            stage: Stage::Preparing(receiver),
            notice: None,
            scroller: Scroller::default(),
            horizontal_scroll: 0,
            throbber: ThrobberState::default(),
        });
    }

    fn poll_view(&mut self) -> Option<Action> {
        let view = self.view.as_mut()?;
        view.throbber.calc_next();
        match &mut view.stage {
            Stage::Preparing(receiver) => {
                let result = poll(receiver)?;
                self.finish_preparing(result)
            }
            Stage::Checking(receiver) => {
                let result = poll(receiver)?;
                self.finish_checking(result)
            }
            Stage::Applying { .. } => self.poll_apply(),
            Stage::Ready => None,
        }
    }

    fn finish_preparing(&mut self, result: Result<Candidate>) -> Option<Action> {
        let view = self.view.as_mut()?;
        view.stage = Stage::Ready;
        match result {
            Ok(candidate) => view.set_candidate(candidate),
            Err(error) => return Some(self.candidate_error(error)),
        }
        None
    }

    fn finish_checking(&mut self, result: Result<Candidate>) -> Option<Action> {
        let view = self.view.as_mut()?;
        view.stage = Stage::Ready;
        let candidate = match result {
            Ok(candidate) => candidate,
            Err(error) => return Some(self.candidate_error(error)),
        };
        // Changed output needs a second confirmation before it can be written.
        if view.candidate.as_ref().is_none_or(|previous| previous.digest != candidate.digest) {
            view.set_candidate(candidate);
            view.notice = Some(Notice::Changed);
            return None;
        }

        match self.applied_profile.check_apply(&view.id, &view.name, &candidate.digest) {
            ApplyDecision::Apply => {
                let applier = self.applier.clone()?;
                view.stage = Stage::Applying {
                    events: spawn_apply(applier, candidate.yaml, self.actions.clone()),
                    step: ApplyStep::Validate,
                };
            }
            ApplyDecision::Unchanged => view.notice = Some(Notice::Unchanged),
            ApplyDecision::Reassigned => {
                view.notice = Some(Notice::Unchanged);
                let _ = self.actions.send(ManageAction::ProfileApplied.into());
            }
        }
        None
    }

    fn candidate_error(&self, error: anyhow::Error) -> Action {
        if let Some(view) = &self.view {
            tracing::warn!(profile_id = %view.id, error = %format_args!("{error:#}"),
                "Could not generate profile candidate");
            // A failed recheck keeps the previous preview available.
            if view.candidate.is_none() {
                let _ = self.actions.send(self.close_action());
            }
        }
        Action::Error(("actions.view_preview", error).into())
    }

    fn poll_apply(&mut self) -> Option<Action> {
        let view = self.view.as_mut()?;
        let Stage::Applying { events, step } = &mut view.stage else { return None };
        let result = loop {
            match events.try_recv() {
                Ok(ApplyEvent::Started(next)) => *step = next,
                Ok(ApplyEvent::Finished(result)) => break result,
                Ok(ApplyEvent::Cancelled) => {
                    view.stage = Stage::Ready;
                    return None;
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    break Err(anyhow!("Profile task stopped").into());
                }
            }
        };
        let step = *step;
        view.stage = Stage::Ready;
        self.finish_apply(step, result)
    }

    fn finish_apply(
        &mut self,
        step: ApplyStep,
        result: Result<(), BackendError>,
    ) -> Option<Action> {
        let view = self.view.as_mut()?;
        match result {
            Ok(()) => {
                view.notice = Some(Notice::Applied(step));
                if step == ApplyStep::Reload {
                    let _ = self.actions.send(Action::CoreStateChanged);
                }
                // Without a running Core there is nothing left to reload.
                self.record_applied(true);
                None
            }
            Err(error) => {
                tracing::warn!(profile_id = %view.id, ?step, error = %format_args!("{error:#}"),
                    "Profile apply failed");
                view.notice = Some(Notice::ApplyFailed(step));
                if step == ApplyStep::Reload {
                    // The file was written before the reload failed.
                    self.record_applied(false);
                }
                Some(Action::Error(("actions.apply_profile", format!("{error:#}")).into()))
            }
        }
    }

    fn record_applied(&self, reloaded: bool) {
        let Some(view) = &self.view else { return };
        let Some(candidate) = &view.candidate else { return };
        if self.applied_profile.record(&view.id, &view.name, candidate.digest.clone(), reloaded) {
            let _ = self.actions.send(ManageAction::ProfileApplied.into());
        }
    }

    fn open_in_viewer(&self) -> Option<Action> {
        let view = self.view.as_ref()?;
        Some(view.candidate.as_ref()?.open_in_viewer().unwrap_or_else(|error| {
            tracing::warn!(profile_id = %view.id, error = %format_args!("{error:#}"),
                "Could not prepare profile candidate for the viewer");
            Action::Error(("actions.view_preview", error).into())
        }))
    }

    fn check_before_apply(&mut self) -> Option<Action> {
        self.applier.as_ref()?;
        let view = self.view.as_mut()?;
        let receiver =
            load_candidate(self.profile_storage.clone(), view.id.clone(), self.api.clone());
        view.notice = None;
        view.stage = Stage::Checking(receiver);
        Some(Action::RefreshShortcuts)
    }
}

fn load_candidate(storage: ProfileStorage, id: String, api: MihomoApiConfig) -> CandidateReceiver {
    let (sender, receiver) = oneshot::channel();
    tokio::task::spawn_blocking(move || {
        let _ = sender.send(Candidate::load(&storage, &id, &api));
    });
    receiver
}

fn spawn_apply(
    applier: Arc<dyn ProfileApplier>,
    yaml: Arc<str>,
    actions: mpsc::UnboundedSender<Action>,
) -> mpsc::UnboundedReceiver<ApplyEvent> {
    let (progress, events) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let result = apply_with_trust(applier.as_ref(), yaml, &actions, &progress).await;
        let event = match result {
            Err(BackendError::Cancelled) => ApplyEvent::Cancelled,
            result => ApplyEvent::Finished(result),
        };
        let _ = progress.send(event);
    });
    events
}

async fn apply_with_trust(
    applier: &dyn ProfileApplier,
    yaml: Arc<str>,
    actions: &mpsc::UnboundedSender<Action>,
    progress: &mpsc::UnboundedSender<ApplyEvent>,
) -> Result<(), BackendError> {
    let mut approval = None;
    loop {
        let request = ApplyProfile {
            yaml: Arc::clone(&yaml),
            progress: progress.clone(),
            actions: actions.clone(),
            approval,
        };
        match applier.apply(request).await {
            Err(BackendError::ConfirmationRequired(identity)) => {
                if !confirm_mihomo_trust(actions, &identity).await {
                    return Err(BackendError::Cancelled);
                }
                approval = Some(identity);
            }
            result => return result,
        }
    }
}

impl PopupComponent for ProfileViewComponent {
    fn popup_id(&self) -> PopupId {
        PopupId::Manage(ManagePopupId::ProfileView)
    }
}

impl Component for ProfileViewComponent {
    fn shortcuts(&self) -> Vec<Shortcut> {
        let mut shortcuts = Vec::with_capacity(8);
        let Some(view) = &self.view else { return shortcuts };
        if !matches!(view.stage, Stage::Applying { .. }) {
            shortcuts.push(Shortcut::new(vec![
                Fragment::key("q"),
                Fragment::sep("/"),
                Fragment::key("Esc"),
            ]));
        }
        if view.can_scroll() {
            shortcuts.push(Shortcut::new(vec![
                Fragment::key(arrow::LEFT),
                Fragment::sep("/"),
                Fragment::key(arrow::UP),
                Fragment::sep("/"),
                Fragment::key("PgUp"),
                Fragment::sep("/"),
                Fragment::key("g"),
                Fragment::label("shortcuts.nav"),
                Fragment::key("G"),
                Fragment::sep("/"),
                Fragment::key("PgDn"),
                Fragment::sep("/"),
                Fragment::key(arrow::DOWN),
                Fragment::sep("/"),
                Fragment::key(arrow::RIGHT),
            ]));
            if matches!(view.stage, Stage::Ready) {
                shortcuts.push(shortcut!("view", 0));
                if self.applier.is_some() {
                    shortcuts.push(Shortcut::key_label(key::ENTER, "shortcuts.apply"));
                }
            }
        }

        shortcuts
    }

    fn handle_key_event(&mut self, event: KeyEvent) -> Result<Option<Action>> {
        let Some(view) = &mut self.view else { return Ok(None) };
        let applying = matches!(view.stage, Stage::Applying { .. });
        if matches!(
            (event.code, event.modifiers),
            (KeyCode::Esc | KeyCode::Char('q'), KeyModifiers::NONE)
        ) {
            return Ok((!applying).then(|| self.close_action()));
        }
        if !view.can_scroll() || view.scroller.handle_key_event(event).is_consumed() {
            return Ok(None);
        }
        if event.modifiers != KeyModifiers::NONE {
            return Ok(None);
        }
        match event.code {
            KeyCode::Left => view.horizontal_scroll = view.horizontal_scroll.saturating_sub(1),
            KeyCode::Right => view.horizontal_scroll = view.horizontal_scroll.saturating_add(1),
            KeyCode::Char('v') if !applying => return Ok(self.open_in_viewer()),
            KeyCode::Enter if !applying => return Ok(self.check_before_apply()),
            _ => {}
        }
        Ok(None)
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        let before = self.stage();
        match action {
            Action::Manage(ManageAction::ProfileViewRequest(profile)) if self.view.is_none() => {
                self.open_preview(&profile);
            }
            Action::Tick => {
                if let Some(action) = self.poll_view() {
                    // The error popup restores the current shortcuts when it closes.
                    return Ok(Some(action));
                }
            }
            _ => return Ok(None),
        }
        Ok((before != self.stage()).then_some(Action::RefreshShortcuts))
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        self.draw_preview(frame, area)
    }
}
