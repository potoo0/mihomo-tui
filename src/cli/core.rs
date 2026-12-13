use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use clap::Subcommand;

use crate::config;
use crate::mihomo::{BackendError, CoreAction, CoreManager};

#[derive(Debug, Subcommand)]
pub(super) enum Command {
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
        let manager = CoreManager::new(&config);
        tokio::task::spawn_blocking(move || self.manage(manager))
            .await
            .context("Mihomo command was interrupted")?
    }

    fn manage(self, manager: Option<CoreManager>) -> Result<()> {
        let action = match self {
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
                eprint!("Trust this Mihomo executable?\n{identity}\n[y/N] ");
                io::stderr().flush()?;
                let mut answer = String::new();
                io::stdin().read_line(&mut answer)?;
                ensure!(
                    answer.trim().eq_ignore_ascii_case("y"),
                    "Mihomo executable was not approved"
                );
                manager.trust(identity)?;
                manager.run(action)?
            }
            result => result?,
        };
        println!("Mihomo: {snapshot}");
        Ok(())
    }
}
