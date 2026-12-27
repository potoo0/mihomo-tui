use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use tokio::task::spawn_blocking;

use super::Service;
use crate::mihomo::apply::{ApplyTarget, validate};
use crate::mihomo::paths::ConfigRequirement;
use crate::mihomo::process::Executable;
use crate::mihomo::{
    ApplyProfile, ApplyStep, BackendError, MihomoPaths, ProfileApplier, ServiceStatus,
};

#[async_trait]
impl ProfileApplier for Service {
    async fn apply(&self, request: ApplyProfile) -> Result<(), BackendError> {
        request.started(ApplyStep::Validate);
        let backend = self.clone();
        let yaml = request.yaml.clone();
        let target = spawn_blocking(move || backend.prepare_apply(&yaml))
            .await
            .context("Mihomo validation task stopped")??;
        request.write_and_reload(target, &self.api).await
    }
}

impl Service {
    fn prepare_apply(&self, yaml: &str) -> Result<ApplyTarget, BackendError> {
        let paths = &self.config.paths;
        paths.check_files(ConfigRequirement::AllowMissing)?;
        let properties = self.properties()?;
        // Only a running systemd unit can be reloaded. External processes are irrelevant here.
        let reload = properties.running_pid().is_some();
        let status = properties.service_status(&self.config);
        ensure_matching_paths(&status, paths)?;
        if let Some(warning) = status.paths_warning() {
            tracing::warn!(unit = %self.config.unit_name, "{warning}");
        }
        let path = paths.resolve_config_path(ConfigRequirement::for_apply(reload))?;
        let executable = Executable::open_for_service(&paths.core_path)?;
        validate(paths, executable.path(), yaml)?;
        Ok(ApplyTarget::service(path, reload))
    }
}

/// Refuse a mismatched unit even when stopped: its next start would ignore the written file.
fn ensure_matching_paths(status: &ServiceStatus, manage: &MihomoPaths) -> Result<()> {
    if status.paths_match() == Some(false) {
        let name = env!("CARGO_PKG_NAME");
        let remedy = if status.managed {
            format!(
                "Run `{name} core install` to regenerate the unit from manage.*, or align \
                 manage.* with the unit"
            )
        } else {
            format!(
                "Align manage.* with the unit; `{name} core install --force` would replace it \
                 with a unit generated from manage.*"
            )
        };
        let unit =
            status.paths.as_ref().map_or_else(|| "unknown paths".to_owned(), ToString::to_string);
        bail!(
            "The service unit starts Mihomo with paths that differ from manage.*: the unit uses \
             {unit}; manage.* is {manage}. {remedy}"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn manage() -> MihomoPaths {
        MihomoPaths {
            core_path: PathBuf::from("/usr/bin/mihomo"),
            data_dir: PathBuf::from("/etc/mihomo"),
            config_path: PathBuf::from("/etc/mihomo/config.yaml"),
        }
    }

    fn status(managed: bool, paths_match: Option<bool>) -> ServiceStatus {
        ServiceStatus {
            unit_name: "mihomo.service".to_owned().try_into().unwrap(),
            installed: true,
            loaded: Some(true),
            starts_at_boot: Some(false),
            managed,
            unit_path: Some(PathBuf::from("/etc/systemd/system/mihomo.service")),
            paths: None,
            path_matches: paths_match.map(|config| crate::mihomo::PathMatches {
                core: true,
                data: true,
                config,
            }),
            config_path_allowed: true,
        }
    }

    #[test]
    fn matching_or_unknown_paths_allow_apply() -> Result<()> {
        let manage = manage();
        ensure_matching_paths(&status(true, Some(true)), &manage)?;
        // Unknown paths cannot be proven wrong; the Service tab warns about them instead.
        ensure_matching_paths(&status(true, None), &manage)
    }

    #[test]
    fn unit_paths_that_differ_from_manage_are_refused() -> Result<()> {
        let manage = manage();
        for (managed, remedy) in
            [(true, "core install` to regenerate"), (false, "core install --force`")]
        {
            let mut status = status(managed, Some(false));
            status.paths = Some(MihomoPaths {
                config_path: PathBuf::from("/etc/mihomo/other.yaml"),
                ..manage.clone()
            });
            let error = ensure_matching_paths(&status, &manage).unwrap_err().to_string();
            assert!(error.contains("/etc/mihomo/other.yaml"), "{error}");
            assert!(error.contains(remedy), "{error}");
        }
        Ok(())
    }
}
