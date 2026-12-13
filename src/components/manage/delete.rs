use anyhow::Result;
use ratatui::text::Line;
use throbber_widgets_tui::ThrobberState;
use tokio::sync::mpsc::error::TryRecvError as ApprovalError;
use tokio::sync::mpsc::{Receiver, channel};
use tokio::sync::oneshot;
use tokio::sync::oneshot::error::TryRecvError as DeletionError;

use crate::app::message::{MsgBoxRequest, MsgBoxSize};
use crate::ui::status::{Status, StatusWidget};

/// A deletion confirmed through a message box and run in the background.
///
/// The flow keeps the receiving end of the message-box approval, so the owning
/// component learns about the answer and the background result on its own ticks;
/// the message box itself never waits.
#[derive(Default)]
pub(super) struct DeleteFlow {
    target: Option<String>,
    approval: Option<Receiver<()>>,
    deletion: Option<Deletion>,
}

struct Deletion {
    throbber: ThrobberState,
    result: oneshot::Receiver<Result<()>>,
}

pub(super) enum DeleteEvent {
    /// The message box was dismissed or replaced without confirming.
    Cancelled,
    /// The background deletion finished.
    Finished { target: String, result: Result<()> },
}

impl DeleteFlow {
    /// Whether a confirmation or a deletion is still in flight.
    pub(super) fn is_busy(&self) -> bool {
        self.approval.is_some() || self.deletion.is_some()
    }

    /// Whether the background deletion is running; the component locks its keys then.
    pub(super) fn is_deleting(&self) -> bool {
        self.deletion.is_some()
    }

    /// Asks for confirmation of deleting `target` and returns the request for the
    /// component to hand back as an action.
    pub(super) fn request(
        &mut self,
        target: &str,
        title: &'static str,
        body: Vec<Line<'static>>,
        size: MsgBoxSize,
    ) -> MsgBoxRequest {
        let (approve, approval) = channel(1);
        self.target = Some(target.to_owned());
        self.approval = Some(approval);
        MsgBoxRequest::confirm(title, body, size, approve)
    }

    /// Advances the flow on a tick; `start` launches the deletion once confirmed.
    pub(super) fn tick(
        &mut self,
        start: impl FnOnce(&str) -> oneshot::Receiver<Result<()>>,
    ) -> Option<DeleteEvent> {
        if let Some(approval) = self.approval.as_mut() {
            let answer = approval.try_recv();
            return match answer {
                Ok(()) => {
                    self.approval = None;
                    let target = self.target.as_deref().unwrap_or_default().to_owned();
                    self.deletion = Some(Deletion {
                        throbber: ThrobberState::default(),
                        result: start(&target),
                    });
                    None
                }
                Err(ApprovalError::Empty) => None,
                Err(ApprovalError::Disconnected) => {
                    self.approval = None;
                    self.target = None;
                    Some(DeleteEvent::Cancelled)
                }
            };
        }
        let deletion = self.deletion.as_mut()?;
        deletion.throbber.calc_next();
        let result = match deletion.result.try_recv() {
            Ok(result) => result,
            Err(DeletionError::Empty) => return None,
            Err(DeletionError::Closed) => Err(anyhow::anyhow!("Deletion task stopped")),
        };
        self.deletion = None;
        Some(DeleteEvent::Finished { target: self.target.take().unwrap_or_default(), result })
    }

    /// The `Deleting` status line while the background deletion is running.
    pub(super) fn status(&self) -> Option<Line<'static>> {
        self.deletion
            .as_ref()
            .map(|deletion| StatusWidget::new(Status::Deleting).line(&deletion.throbber))
    }
}

/// Runs `delete` on the blocking pool and hands back its result.
pub(super) fn spawn_deletion(
    delete: impl FnOnce() -> Result<()> + Send + 'static,
) -> oneshot::Receiver<Result<()>> {
    let (sender, result) = oneshot::channel();
    tokio::task::spawn_blocking(move || {
        let _ = sender.send(delete());
    });
    result
}
