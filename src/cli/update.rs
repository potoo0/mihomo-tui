use std::ffi::OsString;
use std::{env, thread};

use anyhow::{Context, Result, anyhow};

use super::TuiOptions;
use crate::version_update::{self, RestartOutcome};

pub(super) fn run(options: TuiOptions) -> Result<()> {
    let exe_path = env::current_exe().context("get current exe path")?;
    match thread::spawn(version_update::update_app)
        .join()
        .map_err(|_| anyhow!("TUI upgrade thread panicked"))?
    {
        Ok(self_update::VersionStatus::UpToDate(version)) => {
            println!("TUI is already up to date ({version}).");
        }
        Ok(self_update::VersionStatus::Updated(version)) => {
            println!("TUI upgraded to {version}.");
            return match version_update::restart_app_with_args(&exe_path, restart_args(options))? {
                RestartOutcome::Restarted => Ok(()),
                RestartOutcome::Unsupported => {
                    println!(
                        "Auto restart is not supported on Windows. \
                         Please restart to use the new version."
                    );
                    Ok(())
                }
            };
        }
        Ok(status) => {
            return Err(anyhow!("unexpected self-update status: {status}"));
        }
        Err(e) => {
            tracing::error!(error = ?e, "TUI self-upgrade failed");
            return Err(e);
        }
    }
    Ok(())
}

fn restart_args(options: TuiOptions) -> Vec<OsString> {
    let mut args = Vec::new();
    if let Some(path) = options.config {
        let mut config = OsString::from("--config=");
        config.push(path);
        args.push(config);
    }
    if let Some(enabled) = options.runtime_config {
        args.push(format!("--runtime-config={enabled}").into());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_tui_options_when_restarting_after_update() {
        assert_eq!(
            restart_args(TuiOptions { config: Some("update".into()), runtime_config: Some(false) }),
            ["--config=update", "--runtime-config=false"].map(OsString::from),
        );
        assert!(restart_args(TuiOptions { config: None, runtime_config: None }).is_empty());
    }
}
