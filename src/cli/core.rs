use std::io::{self, IsTerminal};
use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use clap::Subcommand;

use crate::config;
use crate::mihomo::{
    BackendError, CoreAction, CoreManager, InstallOptions, Service, ServiceBackend, download,
};
use crate::utils::confirmation::confirm;

#[derive(Debug, Subcommand)]
pub(super) enum Command {
    /// Download a Mihomo release without restarting it.
    Download {
        /// Exact GitHub release tag (defaults to the latest stable release).
        #[arg(long)]
        version: Option<String>,
        /// Exact release asset name, for non-interactive selection.
        #[arg(long)]
        asset: Option<String>,
        /// Destination binary path (defaults to manage.core-path).
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Install or update a system service.
    Install {
        /// Allow replacing a unit whose ownership could not be confirmed.
        #[arg(long)]
        force: bool,
    },
    /// Uninstall the system service.
    Uninstall,
    /// Show the managed Core status.
    Status,
    /// Start the managed Core.
    Start,
    /// Stop the managed Core.
    Stop,
    /// Restart the managed Core.
    Restart,
}

impl Command {
    pub(super) async fn run(self, config_path: Option<PathBuf>) -> Result<()> {
        let config = config::load(config_path)?;
        if let Self::Download { version, asset, output } = self {
            return download::run(&config, version.as_deref(), asset.as_deref(), output).await;
        }
        let manager = CoreManager::new(&config);
        tokio::task::spawn_blocking(move || self.manage(manager))
            .await
            .context("Mihomo command was interrupted")?
    }

    fn manage(self, manager: Option<CoreManager>) -> Result<()> {
        let service = manager.as_ref().and_then(CoreManager::service);
        let action = match self {
            Self::Download { .. } => unreachable!("handled asynchronously in run"),
            Self::Install { force } => {
                let service = service.context("Core install requires manage.mode: service")?;
                let force = force || confirm_overwrite(service)?;
                let status = service.install(InstallOptions { force })?;
                println!("{status}");
                return Ok(());
            }
            Self::Uninstall => {
                let service = service.context("Core uninstall requires manage.mode: service")?;
                service.uninstall()?;
                println!("Mihomo service uninstalled");
                return Ok(());
            }
            Self::Status => CoreAction::Status,
            Self::Start => CoreAction::Start,
            Self::Stop => CoreAction::Stop,
            Self::Restart => CoreAction::Restart,
        };

        let manager = manager.context("Configure local Mihomo management")?;
        let snapshot = match manager.run(action) {
            Err(BackendError::ConfirmationRequired(identity)) => {
                ensure!(
                    io::stdin().is_terminal(),
                    "Confirm the Mihomo executable in a terminal before running this command:\n{identity}"
                );
                ensure!(
                    confirm(format_args!("Trust this Mihomo executable?\n{identity}\n"))?,
                    "Mihomo executable was not approved"
                );
                manager.trust(identity)?;
                manager.run(action)?
            }
            result => result?,
        };
        println!("{snapshot}");
        Ok(())
    }
}

/// Asks before replacing a unit whose ownership is uncertain.
///
/// Returns `false` when the unit is absent or already managed, so no confirmation is needed.
fn confirm_overwrite(service: &Service) -> Result<bool> {
    let status = service.inspect_service()?;
    if !status.is_foreign() {
        return Ok(false);
    }
    let unit = status.unit_label();
    ensure!(
        io::stdin().is_terminal(),
        "Cannot confirm that mihomo-tui manages {unit:?}; re-run with --force to overwrite it"
    );
    ensure!(
        confirm(format_args!(
            "Cannot confirm that mihomo-tui manages {unit:?}.\n\
             Overwrite it with the paths from manage.mode: service?"
        ))?,
        "Core install cancelled"
    );
    Ok(true)
}
