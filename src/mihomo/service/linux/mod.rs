mod apply;
mod properties;
mod template;
mod unit;

use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use tokio::runtime::Handle;
use tokio::time::timeout;

use self::properties::UnitProperties;
use super::ServiceConfig;
use crate::config::MihomoApiConfig;
use crate::mihomo::paths::ConfigRequirement;
use crate::mihomo::privilege::{CommandExt, Privilege};
use crate::mihomo::{
    BackendError, CoreAction, CoreBackend, CoreSnapshot, CoreStatus, ServiceBackend,
};
use crate::utils::signal::SigintGuard;

#[derive(Clone)]
pub struct Service {
    config: ServiceConfig,
    privilege: Privilege,
    api: MihomoApiConfig,
}

impl CoreBackend for Service {
    fn run(&self, action: CoreAction) -> Result<CoreSnapshot, BackendError> {
        let core = match action {
            CoreAction::Status => return self.snapshot(),
            CoreAction::Start => self.launch("start")?,
            CoreAction::Stop => self.stop_unit()?,
            CoreAction::Restart => self.launch("restart")?,
        };
        Ok(core.into())
    }
}

impl Service {
    fn properties(&self) -> Result<UnitProperties> {
        // Service operations run on the blocking pool. Drive D-Bus I/O on the existing runtime.
        let unit = self.config.unit_name.as_ref();
        Handle::current()
            .block_on(timeout(Duration::from_secs(25), UnitProperties::load(unit)))
            .with_context(|| format!("Timed out reading systemd unit {unit}"))?
    }

    fn snapshot(&self) -> Result<CoreSnapshot, BackendError> {
        let config = &self.config;
        let properties = self.properties()?;
        let core = properties.core_status(&config.paths.core_path)?;
        Ok(CoreSnapshot { core, service: Some(properties.service_status(config)) })
    }

    fn launch(&self, action: &str) -> Result<CoreStatus, BackendError> {
        let status = self.inspect_service()?;
        if !status.installed {
            return Err(anyhow!(
                "Mihomo service unit {} is not installed; run `{} core install` first",
                self.config.unit_name,
                env!("CARGO_PKG_NAME")
            )
            .into());
        }
        if let Some(warning) = status.paths_warning() {
            tracing::warn!(unit = %self.config.unit_name, "{warning}");
        }
        // Refuse to start without a configuration: Mihomo would write a default one as root
        // and run with it, which looks healthy but proxies nothing.
        self.config.paths.check_files(ConfigRequirement::Required)?;
        if let Some(warning) = crate::mihomo::endpoint::check(&self.api, &self.config.paths) {
            tracing::warn!(unit = %self.config.unit_name, "{warning}");
        }
        self.control_unit(action)
    }

    fn stop_unit(&self) -> Result<CoreStatus, BackendError> {
        if !self.properties()?.installed() {
            return Ok(CoreStatus::Stopped);
        }
        self.control_unit("stop")
    }

    fn control_unit(&self, action: &str) -> Result<CoreStatus, BackendError> {
        let guard = SigintGuard::install().context("Handle SIGINT during service control")?;
        self.privilege.authenticate(&guard)?;
        self.privilege
            .command("systemctl")
            .args([action, "--", self.config.unit_name.as_ref()])
            .run_checked()?;
        Ok(self.properties()?.core_status(&self.config.paths.core_path)?)
    }
}
