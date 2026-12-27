use std::ffi::OsStr;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio, id};
use std::time::Duration;
use std::{fs, thread};

use anyhow::{Context, Result, bail, ensure};
use rustix::fs::{Access, Mode, access};
use rustix::process::{setsid, umask};

use super::{Direct, RunningCore, State, logs};
use crate::mihomo::paths::ConfigRequirement;
use crate::mihomo::process::{Executable, ProcessRecord, open_pidfd};
use crate::mihomo::{BackendError, endpoint};

pub struct PreparedLaunch {
    executable: Executable,
    config_path: PathBuf,
}

impl Direct {
    /// Complete preflight before Restart stops a running Core.
    pub(super) fn prepare_launch(&self, state: &State) -> Result<PreparedLaunch, BackendError> {
        let paths = &self.config.paths;
        paths.check_files(ConfigRequirement::Required)?;
        let executable = Executable::open(&paths.core_path)?;
        executable.require_trust(&state.paths.trust)?;
        let config_path = paths.resolve_config_path(ConfigRequirement::Required)?;
        // The detached process must be stoppable on this kernel.
        open_pidfd(id())?;
        self.prepare_data_dir()?;
        Ok(PreparedLaunch { executable, config_path })
    }

    pub(super) fn build_command(&self, prepared: &PreparedLaunch) -> Command {
        let paths = &self.config.paths;
        let mut command = Command::new(prepared.executable.path());
        command
            .current_dir(&paths.data_dir)
            .arg("-d")
            .arg(&paths.data_dir)
            .arg("-f")
            .arg(&prepared.config_path)
            // Mihomo reloads only files below its data directory or one of `SAFE_PATHS`.
            .env(
                "SAFE_PATHS",
                safe_paths(&prepared.config_path, std::env::var_os("SAFE_PATHS").as_deref()),
            )
            .stdin(Stdio::null());
        // Runs in the child between fork and exec: umask makes the files Mihomo creates
        // private, and setsid detaches it from the TUI's terminal and process group.
        // SAFETY: the post-fork closure uses only async-signal-safe system calls.
        unsafe {
            command.pre_exec(|| {
                umask(Mode::RWXG | Mode::RWXO);
                setsid()?;
                Ok(())
            });
        }
        command
    }

    /// Start in a private session and keep a record only if startup succeeds.
    pub(super) fn launch(&self, state: &State, prepared: PreparedLaunch) -> Result<u32> {
        let log_path = &state.paths.log;
        if let Some(warning) = endpoint::check(&self.api, &self.config.paths) {
            tracing::warn!("{warning}");
        }
        let mut command = self.build_command(&prepared);
        let PreparedLaunch { executable, config_path } = prepared;
        let log = logs::rotate_and_open(log_path, self.config.log_max_archives)?;
        command.stdout(Stdio::from(log.try_clone()?)).stderr(Stdio::from(log));
        let mut child =
            command.spawn().with_context(|| format!("Launch {:?}", executable.path()))?;
        let pid = child.id();
        let record = ProcessRecord::read(pid)
            .and_then(|record| record.context("Mihomo exited during startup"))
            .and_then(|process| state.save_record(&RunningCore { process, config_path }));
        if let Err(error) = record {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error).with_context(|| format!("Start Mihomo (see {log_path:?})"));
        }

        // Catch early configuration failures without treating API readiness as process status.
        thread::sleep(Duration::from_millis(150));
        if let Some(status) = child.try_wait()? {
            state.clear_record()?;
            bail!("Mihomo exited during startup ({status}). See {log_path:?}");
        }

        thread::spawn(move || {
            // Reap the detached child in the background: std never waits on dropped `Child`
            // handles, and launch cannot block until Mihomo exits.
            if let Err(error) = child.wait() {
                tracing::warn!(pid, %error, "Could not reap Mihomo");
            }
        });
        Ok(pid)
    }

    /// The child must be able to enter its working directory before exec.
    pub(super) fn prepare_data_dir(&self) -> Result<()> {
        let data_dir = &self.config.paths.data_dir;
        fs::DirBuilder::new().recursive(true).mode(0o700).create(data_dir).with_context(|| {
            format!(
                "Create Mihomo data directory {data_dir:?}; \
                 use a directory you own or manage.mode: service"
            )
        })?;
        ensure!(
            access(data_dir, Access::WRITE_OK | Access::EXEC_OK).is_ok(),
            "Mihomo data directory {data_dir:?} is not writable or searchable by the current user; \
             Direct runs Mihomo as the current user, so use a directory you own or manage.mode: service"
        );
        Ok(())
    }
}

/// The `SAFE_PATHS` value for a Core started by this backend: the configuration directory,
/// followed by whatever the environment already lists.
pub fn safe_paths(config_path: &Path, inherited: Option<&OsStr>) -> String {
    let directory = config_path.parent().unwrap_or(config_path);
    let mut value = directory.to_string_lossy().into_owned();
    if let Some(inherited) = inherited.filter(|inherited| !inherited.is_empty()) {
        value.push(':');
        value.push_str(&inherited.to_string_lossy());
    }
    value
}
