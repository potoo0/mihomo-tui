use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::{fmt, fs, io};

use anyhow::{Context, Result, ensure};
use tokio::sync::oneshot;

use super::BackendError;
use crate::mihomo::file::FileMode;
use crate::mihomo::privilege::{Privilege, check_directory_path, check_existing_ancestor};
use crate::utils::confirmation::confirm_interruptible;
use crate::utils::signal::SigintGuard;

type ApplyResult = Result<(), BackendError>;

#[derive(Clone)]
pub struct ProtectedProfileApply {
    request: Arc<Mutex<Option<WriteRequest>>>,
}

pub struct WriteRequest {
    target: PathBuf,
    mode: FileMode,
    yaml: Arc<str>,
    result: oneshot::Sender<ApplyResult>,
}

impl fmt::Debug for ProtectedProfileApply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProtectedProfileApply").finish_non_exhaustive()
    }
}

impl ProtectedProfileApply {
    /// `mode` is the one the write would have used without administrator rights.
    pub(super) fn new(
        target: PathBuf,
        mode: FileMode,
        yaml: Arc<str>,
    ) -> (Self, oneshot::Receiver<ApplyResult>) {
        let (result, receiver) = oneshot::channel();
        let request = WriteRequest { target, mode, yaml, result };
        (Self { request: Arc::new(Mutex::new(Some(request))) }, receiver)
    }

    fn take_request(&self) -> Option<WriteRequest> {
        let request = self.request.lock().expect("protected profile request lock").take()?;
        (!request.result.is_closed()).then_some(request)
    }

    /// Reject invalid targets before the App releases the terminal.
    pub fn prepare(&self) -> Option<WriteRequest> {
        let request = self.take_request()?;
        if let Err(error) = check_target(&request.target) {
            let _ = request.result.send(Err(error));
            return None;
        }
        Some(request)
    }
}

impl WriteRequest {
    /// Run the write now, but only notify the waiting task after terminal restoration.
    pub fn apply(self) -> impl FnOnce() {
        let outcome = write_protected(&self.target, self.mode, &self.yaml);
        move || {
            let _ = self.result.send(outcome);
        }
    }
}

fn write_protected(target: &Path, mode: FileMode, yaml: &str) -> Result<(), BackendError> {
    let privilege = Privilege::detect();
    let guard = SigintGuard::install().context("Handle SIGINT while the terminal is released")?;
    if !confirm_interruptible("Apply the previewed configuration?", || guard.interrupted())
        .context("Confirm Profile Apply")?
    {
        return Err(BackendError::Cancelled);
    }

    privilege.authenticate(&guard)?;
    let parent = check_target(target)?;
    privilege.create_dir_all(parent)?;
    check_directory_path(parent)?;

    privilege.write_file(target, yaml.as_bytes(), mode)?;
    guard.restore().context("Restore the SIGINT handler")?;
    Ok(())
}

fn check_target(target: &Path) -> Result<&Path, BackendError> {
    let parent = target.parent().context("Mihomo configuration has no parent directory")?;
    check_existing_ancestor(parent)?;
    check_target_file(target)?;
    Ok(parent)
}

fn check_target_file(target: &Path) -> Result<()> {
    // The Apply creates a missing configuration; anything else must be a regular file.
    match fs::symlink_metadata(target) {
        Ok(metadata) => {
            ensure!(metadata.is_file(), "Mihomo configuration {target:?} must be a regular file");
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).with_context(|| format!("Inspect {target:?}")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn accepts_only_missing_or_regular_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("config.yaml");
        let link = dir.path().join("link");
        symlink(&target, &link)?;
        check_target_file(&target)?;
        assert!(check_target_file(dir.path()).is_err());
        assert!(check_target_file(&link).is_err());
        fs::write(&target, "mode: rule")?;
        check_target_file(&target)?;
        assert!(check_target_file(&link).is_err());
        Ok(())
    }

    fn request() -> (ProtectedProfileApply, oneshot::Receiver<ApplyResult>) {
        ProtectedProfileApply::new(
            PathBuf::new(),
            FileMode::Fixed(0o600),
            Arc::from("secret: token"),
        )
    }

    #[test]
    fn clones_share_one_request() {
        let (apply, _receiver) = request();
        let clone = apply.clone();
        assert!(apply.take_request().is_some());
        assert!(clone.take_request().is_none());
    }

    #[test]
    fn skips_requests_without_a_receiver() {
        let (apply, receiver) = request();
        drop(receiver);
        assert!(apply.take_request().is_none());
    }

    #[test]
    fn debug_omits_yaml() {
        let (apply, _receiver) = request();
        let debug = format!("{apply:?}");
        assert!(!debug.contains("secret"));
        assert!(!debug.contains("token"));
    }

    #[test]
    fn invalid_target_reports_failure_without_releasing_the_terminal() {
        let (apply, mut receiver) = request();
        assert!(apply.prepare().is_none());
        assert!(receiver.try_recv().unwrap().is_err());
    }
}
