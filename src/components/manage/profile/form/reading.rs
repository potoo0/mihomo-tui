use std::sync::Arc;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent};
use tokio::sync::oneshot;

use super::editing::EditingStage;
use super::preview::{PreparedProfile, PreviewStage};
use super::{Stage, Transition, poll};
use crate::store::manage::profile::{ProfileMetadata, SourceSnapshot, read_source_with};
use crate::ui::shortcut::Shortcut;

pub(super) struct ReadingStage {
    pending: oneshot::Receiver<Result<PreparedProfile>>,
}

impl ReadingStage {
    pub(super) fn start(metadata: ProfileMetadata) -> Self {
        let (mut tx, pending) = oneshot::channel();
        tokio::spawn(async move {
            let read = async {
                let (snapshot, preview) =
                    read_source_with(&metadata.source, SourceSnapshot::with_preview).await?;
                Ok(PreparedProfile { metadata, snapshot, preview })
            };
            tokio::select! {
                result = read => {
                    let _ = tx.send(result);
                }
                _ = tx.closed() => {}
            }
        });
        Self { pending }
    }

    pub(super) fn shortcuts(&self) -> Vec<Shortcut> {
        vec![Shortcut::key_label("Esc", "shortcuts.back")]
    }

    pub(super) fn handle_key(&self, event: KeyEvent) -> Option<Transition> {
        (event.code == KeyCode::Esc)
            .then(|| Transition::To(Stage::Editing(EditingStage::default())))
    }

    pub(super) fn update(&mut self) -> Option<Transition> {
        Some(match poll(&mut self.pending)? {
            Ok(prepared) => Transition::To(Stage::Preview(PreviewStage::new(Arc::new(prepared)))),
            Err(error) => Transition::Failed {
                stage: Stage::Editing(EditingStage::default()),
                error: ("actions.read_profile_source", error).into(),
            },
        })
    }
}
