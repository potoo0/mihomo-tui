//! Steps shared by the Linux backends that apply a Profile to the Core's configuration file.

use std::fs::{self, File};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rustix::process::{getgid, getuid};
use tempfile::Builder;
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use super::{ApplyEvent, ApplyProfile, ApplyStep};
use crate::api::Api;
use crate::app::action::ManageAction;
use crate::config::MihomoApiConfig;
use crate::mihomo::file::{self, FileMode, WriteOutcome};
use crate::mihomo::privilege::Privilege;
use crate::mihomo::{BackendError, MihomoPaths, ProtectedProfileApply};

/// Mihomo normally checks a configuration in well under a second; the limit only has to
/// cover a first run that still downloads geodata.
const VALIDATION_TIMEOUT: Duration = Duration::from_secs(60);

/// Each group names one database. Mihomo takes the first match in filename order.
const GEO_ASSETS: &[&[&str]] = &[
    &["geoip.metadb", "Country.mmdb", "geoip.db"],
    &["ASN.mmdb"],
    &["GeoIP.dat"],
    &["GeoSite.dat"],
];

const RELOAD_TIMEOUT: Duration = Duration::from_secs(15);

pub struct ApplyTarget {
    path: PathBuf,
    mode: FileMode,
    reload: bool,
}

impl ApplyTarget {
    pub fn direct(path: PathBuf, reload: bool) -> Self {
        // A new configuration must belong to the Direct user even when sudo writes it.
        let owner = (getuid().as_raw(), getgid().as_raw());
        Self { path, mode: FileMode::Preserve { missing_owner: Some(owner) }, reload }
    }

    pub fn service(path: PathBuf, reload: bool) -> Self {
        Self { path, mode: FileMode::Preserve { missing_owner: None }, reload }
    }
}

impl ApplyProfile {
    pub fn started(&self, step: ApplyStep) {
        let _ = self.progress.send(ApplyEvent::Started(step));
    }

    pub async fn write_and_reload(
        self,
        target: ApplyTarget,
        api: &MihomoApiConfig,
    ) -> Result<(), BackendError> {
        self.started(ApplyStep::Write);
        self.write(&target).await?;

        if target.reload {
            // The UI records a pending reload for any failure after this event.
            self.started(ApplyStep::Reload);
            reload_config(api, &target.path).await.context(
                "Configuration was written, but Mihomo could not reload it. Restart the Core to apply it.",
            )?;
        }
        Ok(())
    }

    async fn write(&self, target: &ApplyTarget) -> Result<(), BackendError> {
        let path = target.path.clone();
        let mode = target.mode;
        let yaml = Arc::clone(&self.yaml);
        let outcome = spawn_blocking(move || match Privilege::detect() {
            Privilege::Root => {
                file::write_as_root(&path, yaml.as_bytes(), mode).map(|()| WriteOutcome::Written)
            }
            Privilege::Sudo => file::write_as_user(&path, yaml.as_bytes(), mode),
        })
        .await
        .context("Mihomo configuration write task stopped")??;
        match outcome {
            WriteOutcome::Written => Ok(()),
            WriteOutcome::PermissionRequired => self.write_protected(target).await,
        }
    }

    async fn write_protected(&self, target: &ApplyTarget) -> Result<(), BackendError> {
        let (apply, result) =
            ProtectedProfileApply::new(target.path.clone(), target.mode, Arc::clone(&self.yaml));
        self.actions
            .send(ManageAction::ApplyProtectedProfile(apply).into())
            .context("The terminal is unavailable for protected Profile Apply")?;
        result.await.context("Protected Profile Apply was interrupted")?
    }
}

/// Runs Mihomo's `-t` check in a private scratch home before replacing the live configuration.
/// A check that does not finish within `VALIDATION_TIMEOUT` is killed.
pub fn validate(paths: &MihomoPaths, executable: &Path, yaml: &str) -> Result<()> {
    let home = scratch_home(&paths.data_dir)?;
    let candidate = home.path().join("config.yaml");
    fs::write(&candidate, yaml).context("Write validation file")?;
    let mut command = Command::new(executable);
    command.current_dir(home.path()).args(["-t", "-d"]).arg(home.path()).arg("-f").arg(&candidate);
    run_validation(command, VALIDATION_TIMEOUT)
}

/// Seed the validation home with the same geo databases Mihomo would select in `data_dir`.
pub fn scratch_home(data_dir: &Path) -> Result<tempfile::TempDir> {
    let home = Builder::new()
        .prefix("mihomo-validate-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .context("Create validation directory")?;
    // Mihomo can download missing assets if the data directory is absent or unreadable.
    let Ok(entries) = fs::read_dir(data_dir) else { return Ok(home) };
    let mut names: Vec<_> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort_unstable();
    for aliases in GEO_ASSETS {
        let Some(name) = names.iter().find(|name| {
            aliases.iter().any(|alias| name.eq_ignore_ascii_case(alias))
                && data_dir.join(name).is_file()
        }) else {
            continue;
        };
        let source = data_dir.join(name);
        let destination = home.path().join(name);
        // Mihomo -t unlinks invalid databases before replacing them. Copy through symlinks
        // because relative targets would resolve from the scratch directory.
        if source.is_symlink() || fs::hard_link(&source, &destination).is_err() {
            copy_geo_asset(&source, &destination)?;
        }
    }
    Ok(home)
}

/// Leave missing assets for Mihomo to download, never a partial copy in the scratch home.
pub fn copy_geo_asset(source: &Path, destination: &Path) -> Result<()> {
    if fs::copy(source, destination).is_err()
        && let Err(error) = fs::remove_file(destination)
        && error.kind() != ErrorKind::NotFound
    {
        return Err(error)
            .with_context(|| format!("Remove incomplete geo database {destination:?}"));
    }
    Ok(())
}

/// Capture both streams in a file so a full pipe cannot block the child while we poll.
pub fn run_validation(mut command: Command, limit: Duration) -> Result<()> {
    let mut output = tempfile::tempfile().context("Create the Mihomo validation output file")?;
    command.stdin(Stdio::null()).stdout(output.try_clone()?).stderr(output.try_clone()?);
    let mut child = command.spawn().context("Run Mihomo configuration validation")?;
    let deadline = Instant::now() + limit;
    let failure = loop {
        if let Some(status) = child.try_wait()? {
            if status.success() {
                return Ok(());
            }
            break format!("Mihomo rejected the configuration ({status})");
        }
        if Instant::now() >= deadline {
            // SIGKILL cannot be ignored, so the wait returns once the child is gone.
            child.kill().and_then(|()| child.wait()).context("Stop the timed-out validation")?;
            break format!(
                "Mihomo configuration validation did not finish within {} seconds and was killed",
                limit.as_secs()
            );
        }
        thread::sleep(Duration::from_millis(25));
    };
    let details = read_output(&mut output).unwrap_or_default();
    if details.is_empty() {
        bail!("{failure}");
    }
    bail!("{failure}:\n{details}")
}

/// Keep the final diagnostic even if validation printed a long log first.
fn read_output(output: &mut File) -> std::io::Result<String> {
    const LIMIT: u64 = 64 * 1024;
    let start = output.metadata()?.len().saturating_sub(LIMIT);
    output.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    output.take(LIMIT).read_to_end(&mut bytes)?;
    let text = strip_ansi_escapes::strip_str(String::from_utf8_lossy(&bytes));
    if start > 0 {
        return Ok(format!("[Output truncated to the last 64 KiB]\n{text}"));
    }
    Ok(text)
}

/// Check API reachability and authentication before asking the Core to reload.
/// The version check cannot establish the identity of the running process.
async fn reload_config(api: &MihomoApiConfig, path: &Path) -> Result<()> {
    let client = Api::from_endpoint(api.endpoint.clone(), api.secret.clone())?;
    client.get_version().await.with_context(|| {
        format!(
            "The Mihomo API at {} did not answer `GET /version`; \
             check `mihomo-api` and `mihomo-secret`",
            api.endpoint
        )
    })?;
    timeout(RELOAD_TIMEOUT, client.reload_config(Some(path)))
        .await
        .context("Mihomo reload timed out")?
        .context("Mihomo reload failed")
}
