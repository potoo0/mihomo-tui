mod apply;
mod launch;
mod logs;
mod state;
#[cfg(test)]
mod tests;
mod trust;

use anyhow::{Result, anyhow};

use self::state::RunningCore;
pub use self::state::State;
use super::{DirectConfig, DirectPaths};
use crate::config::MihomoApiConfig;
use crate::mihomo::process::{Executable, find_external};
use crate::mihomo::{
    BackendError, BinaryIdentity, CoreAction, CoreBackend, CoreSnapshot, CoreStatus, DirectBackend,
};

#[derive(Clone)]
pub struct Direct {
    config: DirectConfig,
    api: MihomoApiConfig,
}

/// What the backend sees when an operation starts.
enum Presence {
    /// The recorded process is still the same live process.
    Managed(RunningCore),
    /// A Mihomo process is running, but this backend did not start it.
    Unmanaged(u32),
    /// No live process; `stale` means a record file was left behind.
    Absent { stale: bool },
}

impl DirectBackend for Direct {
    fn new(config: DirectConfig, api: MihomoApiConfig) -> Self {
        Self { config, api }
    }

    fn trust(&self, identity: BinaryIdentity) -> Result<(), BackendError> {
        let state = State::open(DirectPaths::default())?;
        Executable::open(&self.config.paths.core_path)?.approve(&identity, &state.paths.trust)
    }
}

impl CoreBackend for Direct {
    fn run(&self, action: CoreAction) -> Result<CoreSnapshot, BackendError> {
        let state = State::open(DirectPaths::default())?;
        self.run_locked(&state, action).map(Into::into)
    }
}

impl Direct {
    /// Keep the same lock through Stop and the subsequent file cleanup.
    pub fn stop_for_uninstall(&self) -> Result<State> {
        let state = State::try_open(DirectPaths::default())?;
        self.run_locked(&state, CoreAction::Stop)?;
        Ok(state)
    }

    fn run_locked(&self, state: &State, action: CoreAction) -> Result<CoreStatus, BackendError> {
        use CoreAction::{Restart, Start, Status, Stop};
        use Presence::{Absent, Managed, Unmanaged};

        match (action, self.presence(state)?) {
            (Status | Start, Managed(core)) => Ok(CoreStatus::Running(core.process.pid)),
            (Status, Unmanaged(pid)) => Ok(CoreStatus::Unmanaged(pid)),
            (Status, Absent { .. }) => Ok(CoreStatus::Stopped),
            (_, Unmanaged(pid)) => Err(unmanaged_error(pid)),
            (Stop, Managed(core)) => {
                state.stop_managed(&core.process)?;
                Ok(CoreStatus::Stopped)
            }
            (Stop, Absent { stale }) => {
                if stale {
                    state.clear_record()?;
                }
                Ok(CoreStatus::Stopped)
            }
            (Restart, Managed(core)) => {
                let prepared = self.prepare_launch(state)?;
                state.stop_managed(&core.process)?;
                Ok(CoreStatus::Running(self.launch(state, prepared)?))
            }
            (Start | Restart, Absent { stale }) => {
                let prepared = self.prepare_launch(state)?;
                if stale {
                    state.clear_record()?;
                }
                Ok(CoreStatus::Running(self.launch(state, prepared)?))
            }
        }
    }

    fn presence(&self, state: &State) -> Result<Presence> {
        let record = state.load_record()?;
        let stale = record.is_some();
        if let Some(core) = record
            && core.process.is_alive()?
        {
            return Ok(Presence::Managed(core));
        }
        Ok(match find_external(&self.config.paths.core_path)? {
            Some(pid) => Presence::Unmanaged(pid),
            None => Presence::Absent { stale },
        })
    }
}

fn unmanaged_error(pid: u32) -> BackendError {
    anyhow!("Mihomo PID {pid} is outside this Direct backend's control").into()
}
