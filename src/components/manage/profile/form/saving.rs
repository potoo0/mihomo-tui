use std::sync::Arc;

use anyhow::Result;
use tokio::sync::oneshot;

use super::editing::EditingStage;
use super::preview::PreviewStage;
use super::{Stage, Transition, poll};
use crate::store::manage::profile::ProfileStorage;

pub(super) struct SavingStage {
    pub(super) preview: Option<PreviewStage>,
    pending: oneshot::Receiver<Result<String>>,
}

impl SavingStage {
    pub(super) fn start(
        preview: PreviewStage,
        storage: &ProfileStorage,
        id: Option<String>,
    ) -> Self {
        let storage = storage.clone();
        let profile = Arc::clone(&preview.profile);
        Self::spawn(Some(preview), move || match id {
            Some(id) => {
                storage.update(&id, &profile.metadata, &profile.snapshot)?;
                Ok(id)
            }
            None => storage.create(&profile.metadata, &profile.snapshot),
        })
    }

    pub(super) fn rename(storage: &ProfileStorage, id: String, name: String) -> Self {
        let storage = storage.clone();
        Self::spawn(None, move || {
            storage.rename(&id, name)?;
            Ok(id)
        })
    }

    fn spawn(
        preview: Option<PreviewStage>,
        save: impl FnOnce() -> Result<String> + Send + 'static,
    ) -> Self {
        let (tx, pending) = oneshot::channel();
        tokio::task::spawn_blocking(move || {
            let _ = tx.send(save());
        });
        Self { preview, pending }
    }

    pub(super) fn update(&mut self) -> Option<Transition> {
        Some(match poll(&mut self.pending)? {
            Ok(id) => Transition::Saved(id),
            Err(error) => {
                tracing::error!(error = %format!("{error:#}"), "Profile save failed");
                Transition::Failed {
                    stage: self
                        .preview
                        .take()
                        .map_or_else(|| Stage::Editing(EditingStage::default()), Stage::Preview),
                    error: ("actions.save_profile", error).into(),
                }
            }
        })
    }
}
