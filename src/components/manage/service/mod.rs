mod render;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Margin, Rect};
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Wrap};
use throbber_widgets_tui::ThrobberState;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TryRecvError;

use super::applied::AppliedProfile;
use super::direct_storage_files;
use super::trust::confirm_mihomo_trust;
use crate::app::action::{Action, CoreOperation, ManageAction, OperationResult};
use crate::components::{ComponentContext, SubTabComponent};
use crate::config::ManageConfig;
use crate::mihomo::{
    BackendError, CoreAction, CoreManager, CoreStatus, DirectPaths, ServiceStatus,
};
use crate::shortcut;
use crate::store::manage::applied::AppliedState;
use crate::ui::shortcut::Shortcut;
use crate::ui::status::{Status, StatusWidget};

/// How often the status is polled while this sub tab is visible.
const POLL_INTERVAL: Duration = Duration::from_secs(1);
/// Without a running core, every poll scans all processes for one this backend did not
/// start, so it runs less often than the cheap check of a running core.
const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(3);

pub struct ServiceComponent {
    // Configuration and shared handles.
    tui_config_path: PathBuf,
    manage: Option<ManageConfig>,
    direct_files: Option<[(&'static str, String); 2]>,
    manager: Option<Arc<CoreManager>>,
    actions: mpsc::UnboundedSender<Action>,

    // The Profile an Apply wrote last, classified against the configuration file.
    applied_profile: AppliedProfile,
    applied: AppliedState,

    // Core status and the operation in flight.
    status: Option<Result<CoreStatus, BackendError>>,
    service_status: Option<ServiceStatus>,
    pending: Option<PendingOperation>,
    operation_error: Option<String>,
    last_refresh_at: Option<Instant>,
    /// Polled for status only while this sub tab is the selected one.
    visible: bool,
    throbber: ThrobberState,
}

struct PendingOperation {
    action: CoreAction,
    result: mpsc::Receiver<OperationResult>,
}

impl ServiceComponent {
    pub fn new(ctx: &ComponentContext) -> Self {
        let manage = ctx.config.manage.clone();
        let direct_files = match &manage {
            Some(ManageConfig::Direct(_)) => {
                DirectPaths::for_current_user().as_ref().map(direct_storage_files)
            }
            _ => None,
        };
        let manager = CoreManager::new(&ctx.config).map(Arc::new);
        Self {
            tui_config_path: ctx.config_path.clone(),
            manage,
            direct_files,
            manager,
            actions: ctx.actions.clone(),

            applied_profile: AppliedProfile::new(&ctx.config),
            applied: AppliedState::None,

            status: None,
            service_status: None,
            pending: None,
            operation_error: None,
            last_refresh_at: None,
            visible: true,
            throbber: ThrobberState::default(),
        }
    }

    fn refresh(&mut self) {
        if self.pending.is_some() {
            self.poll_operation();
        } else if self.visible && self.should_poll_status() {
            self.run(CoreAction::Status);
        }
    }

    fn poll_operation(&mut self) {
        let Some(operation) = &mut self.pending else { return };
        let result = match operation.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                self.throbber.calc_next();
                return;
            }
            Err(TryRecvError::Disconnected) => {
                Err(anyhow!("Mihomo operation was interrupted").into())
            }
        };
        let action = operation.action;
        self.pending = None;

        match action {
            CoreAction::Status => self.finish_status(result),
            _ => self.finish_control(action, result),
        }
    }

    fn finish_status(&mut self, result: OperationResult) {
        self.last_refresh_at = Some(Instant::now());
        match result {
            Ok(Some(snapshot)) => {
                self.service_status = snapshot.service;
                self.status = Some(Ok(snapshot.core));
            }
            Ok(None) => {}
            Err(error) => {
                self.service_status = None;
                self.status = Some(Err(error));
            }
        }
    }

    fn finish_control(&mut self, action: CoreAction, result: OperationResult) {
        // Refresh the unit details on the next tick after a systemd operation.
        self.last_refresh_at = match &self.manage {
            Some(ManageConfig::Service(_)) => None,
            _ => Some(Instant::now()),
        };
        match result {
            Ok(Some(snapshot)) => {
                if let CoreStatus::Running(pid) = snapshot.core {
                    let reloaded = match action {
                        CoreAction::Restart => true,
                        // Start skips launching an already running Core, so success alone
                        // doesn't mean the Core read the new configuration.
                        CoreAction::Start => {
                            !matches!(self.status, Some(Ok(CoreStatus::Running(old))) if old == pid)
                        }
                        _ => false,
                    };
                    if reloaded {
                        self.applied_profile.mark_reloaded();
                    }
                }
                self.status = Some(Ok(snapshot.core));
            }
            Ok(None) => {}
            Err(error) => self.operation_error = Some(format!("{error:#}")),
        }
        self.refresh_applied();
    }

    fn should_poll_status(&self) -> bool {
        let interval = match &self.status {
            Some(Ok(CoreStatus::Stopped | CoreStatus::Unmanaged(_))) => IDLE_POLL_INTERVAL,
            _ => POLL_INTERVAL,
        };
        self.last_refresh_at.is_none_or(|time| time.elapsed() >= interval)
    }

    fn refresh_applied(&mut self) {
        self.applied = self.applied_profile.refresh();
    }

    fn run(&mut self, action: CoreAction) -> Option<Action> {
        let (operation, result) = CoreOperation::new(self.manager.clone()?, action);
        self.pending = Some(PendingOperation { action, result });
        self.throbber = ThrobberState::default();

        // Status polls never need trust confirmation, so skip the outer async task.
        if action == CoreAction::Status {
            tokio::task::spawn_blocking(move || {
                let result = operation.manager.run(action);
                let _ = operation.result.try_send(result.map(Some));
            });
            return None;
        }

        // Service controls may prompt for sudo, so delegate them to the App,
        // which releases the terminal before running them.
        if operation.manager.service().is_some() {
            return Some(ManageAction::RunService(operation).into());
        }

        let actions = self.actions.clone();
        tokio::spawn(async move {
            let result = run_with_trust(&operation, &actions).await;
            let _ = operation.result.try_send(result);
        });
        None
    }
}

async fn run_with_trust(
    operation: &CoreOperation,
    actions: &mpsc::UnboundedSender<Action>,
) -> OperationResult {
    let mut result = operation.run(None).await;
    while let Err(BackendError::ConfirmationRequired(identity)) = result {
        if !confirm_mihomo_trust(actions, &identity).await {
            return Ok(None);
        }
        result = operation.run(Some(identity)).await;
    }
    result.map(Some)
}

impl SubTabComponent for ServiceComponent {
    fn start(&mut self) -> Result<()> {
        self.refresh_applied();
        self.refresh();
        Ok(())
    }

    fn activate(&mut self) -> Result<Option<Action>> {
        self.visible = true;
        self.refresh_applied();
        self.refresh();
        Ok(None)
    }

    fn deactivate(&mut self) {
        self.visible = false;
    }

    fn shortcuts(&self) -> Vec<Shortcut> {
        if self.manager.is_none() {
            return Vec::new();
        }
        vec![
            shortcut!("start", 0),
            Shortcut::key_label("r", "shortcuts.restart"),
            Shortcut::key_label("x", "shortcuts.stop"),
        ]
    }

    fn status_title(&self) -> Option<Line<'static>> {
        let status = match self.pending.as_ref()?.action {
            CoreAction::Status => return None,
            CoreAction::Start => Status::Starting,
            CoreAction::Restart => Status::Restarting,
            CoreAction::Stop => Status::Stopping,
        };
        Some(StatusWidget::new(status).line(&self.throbber))
    }

    fn handle_key_event(&mut self, key: KeyEvent) -> Result<Option<Action>> {
        if self.manager.is_none()
            || key.modifiers != KeyModifiers::NONE
            || self.pending.as_ref().is_some_and(|operation| operation.action != CoreAction::Status)
        {
            return Ok(None);
        }
        let action = match key.code {
            KeyCode::Char('s') => CoreAction::Start,
            KeyCode::Char('r') => CoreAction::Restart,
            KeyCode::Char('x') => CoreAction::Stop,
            _ => return Ok(None),
        };
        self.operation_error = None;
        Ok(self.run(action))
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        if matches!(action, Action::Tick | Action::Manage(ManageAction::RunService(_))) {
            self.refresh();
        }
        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let area = area.inner(Margin::new(2, 0));
        frame.render_widget(Paragraph::new(self.details()).wrap(Wrap { trim: false }), area);
        Ok(())
    }
}
