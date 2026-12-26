use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
use tokio::task::spawn_blocking;

use super::state::State;
use super::{Direct, DirectPaths, Presence, unmanaged_error};
use crate::mihomo::apply::{ApplyTarget, validate};
use crate::mihomo::paths::ConfigRequirement;
use crate::mihomo::process::Executable;
use crate::mihomo::{ApplyProfile, ApplyStep, BackendError, BinaryIdentity, ProfileApplier};

#[async_trait]
impl ProfileApplier for Direct {
    async fn apply(&self, mut request: ApplyProfile) -> Result<(), BackendError> {
        request.started(ApplyStep::Validate);
        let backend = self.clone();
        let yaml = request.yaml.clone();
        let approval = request.approval.take();
        // Keep the Direct state locked through the write and any reload.
        let (_state, target) = spawn_blocking(move || backend.prepare_apply(&yaml, approval))
            .await
            .context("Mihomo validation task stopped")??;
        request.write_and_reload(target, &self.api).await
    }
}

impl Direct {
    fn prepare_apply(
        &self,
        yaml: &str,
        approval: Option<BinaryIdentity>,
    ) -> Result<(State, ApplyTarget), BackendError> {
        let state = State::open(DirectPaths::default())?;
        let paths = &self.config.paths;
        paths.check_files(ConfigRequirement::AllowMissing)?;
        let presence = self.presence(&state)?;
        let reload = matches!(presence, Presence::Managed(_));
        let target = paths.resolve_config_path(ConfigRequirement::for_apply(reload))?;
        match presence {
            Presence::Managed(core) if target != core.config_path => {
                return Err(anyhow!(
                    "Running Mihomo uses {:?}. Restart it with {:?} before applying a Profile",
                    core.config_path,
                    target
                )
                .into());
            }
            Presence::Unmanaged(pid) => return Err(unmanaged_error(pid)),
            Presence::Managed(_) | Presence::Absent { .. } => {}
        }
        let executable = Executable::open(&paths.core_path)?;
        if let Some(identity) = approval {
            executable.approve(&identity, &state.paths.trust)?;
        } else {
            executable.require_trust(&state.paths.trust)?;
        }
        validate(paths, executable.path(), yaml)?;
        Ok((state, ApplyTarget::direct(target, reload)))
    }
}
