use std::fs;
use std::io::ErrorKind;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

use super::{Service, template};
use crate::config::MihomoApiConfig;
use crate::mihomo::file::FileMode;
use crate::mihomo::privilege::{CommandExt, Privilege};
use crate::mihomo::process::Executable;
use crate::mihomo::{BackendError, InstallOptions, ServiceBackend, ServiceConfig, ServiceStatus};
use crate::utils::signal::SigintGuard;

impl ServiceConfig {
    pub fn unit_path(&self) -> PathBuf {
        Path::new("/etc/systemd/system").join(self.unit_name.as_ref())
    }
}

impl Service {
    /// Allow cancellation during authentication and validation, then keep the guard until
    /// all changes to the unit and systemd have finished.
    fn prepare_change(
        &self,
        guard: &SigintGuard,
        check: impl Fn() -> Result<()>,
    ) -> Result<(), BackendError> {
        if self.privilege == Privilege::Sudo {
            check()?;
            self.privilege.authenticate(guard)?;
        }
        // The unit may have changed while sudo was waiting for a password.
        check()?;
        if guard.interrupted() {
            return Err(BackendError::Cancelled);
        }
        Ok(())
    }

    /// Keep terminal Ctrl+C away from the child during a multi-step unit change.
    fn systemctl(&self, arguments: &[&str]) -> Result<()> {
        self.privilege.command("systemctl").args(arguments).process_group(0).run_checked()
    }
}

impl ServiceBackend for Service {
    fn new(config: ServiceConfig, api: MihomoApiConfig) -> Self {
        Self { config, privilege: Privilege::detect(), api }
    }

    fn inspect_service(&self) -> Result<ServiceStatus, BackendError> {
        Ok(self.properties()?.service_status(&self.config))
    }

    fn install(&self, options: InstallOptions) -> Result<ServiceStatus, BackendError> {
        let config = &self.config;
        let unit_path = config.unit_path();
        let unit = template::render(&config.paths);
        let guard = SigintGuard::install().context("Handle SIGINT during service installation")?;
        self.prepare_change(&guard, || {
            // The unit only names the paths; Mihomo reads the configuration when it starts.
            Executable::open_for_service(&config.paths.core_path)?;
            let status = self.inspect_service()?;
            let target = unit_file_type(&unit_path)?;
            check_replacement(&status, target, options)
        })?;
        // Fixed permissions and a staged rename replace even a symlink without following it.
        self.privilege.write_file(&unit_path, unit.as_bytes(), FileMode::Fixed(0o644))?;
        self.systemctl(&["daemon-reload"])?;
        let action = if config.starts_at_boot { "enable" } else { "disable" };
        self.systemctl(&[action, "--", config.unit_name.as_ref()])?;
        self.inspect_service()
    }

    fn uninstall(&self, guard: &SigintGuard) -> Result<(), BackendError> {
        let unit = self.config.unit_name.as_ref();
        let unit_path = self.config.unit_path();
        self.prepare_change(guard, || {
            let status = self.inspect_service()?;
            ensure!(status.installed, "Mihomo service unit {unit:?} is not installed");
            ensure!(
                status.managed && unit_file_type(&unit_path)?.is_some_and(|file| file.is_file()),
                "Cannot confirm that {unit_path:?} is managed by mihomo-tui"
            );
            Ok(())
        })?;

        self.systemctl(&["stop", "--", unit])?;
        self.systemctl(&["disable", "--", unit])?;
        self.privilege.remove_file(&unit_path)?;
        self.systemctl(&["daemon-reload"])?;
        // A failed unit keeps its state after the file is gone; clearing it is best effort.
        let _ = self.systemctl(&["reset-failed", "--", unit]);
        Ok(())
    }
}

fn unit_file_type(path: &Path) -> Result<Option<fs::FileType>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata.file_type())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("Inspect systemd unit {path:?}")),
    }
}

fn check_replacement(
    status: &ServiceStatus,
    target: Option<fs::FileType>,
    options: InstallOptions,
) -> Result<()> {
    if let Some(file) = target {
        ensure!(file.is_file() || file.is_symlink(), "Invalid unit file for {}", status.unit_name);
    }
    // A file may exist even when systemd reports the unit as not found.
    let vacant = !status.installed && target.is_none();
    let managed = status.managed && target.is_some_and(|file| file.is_file());
    ensure!(
        vacant || managed || options.force,
        "Cannot confirm ownership of {:?}. Use --force to overwrite it",
        status.unit_label()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::properties::UnitProperties;
    use super::template::MANAGED_BY;
    use super::*;
    use crate::mihomo::MihomoPaths;
    use crate::utils::signal::SIGINT_TEST_LOCK;

    fn config(unit: &str) -> ServiceConfig {
        ServiceConfig {
            paths: MihomoPaths {
                core_path: PathBuf::from("/usr/bin/mihomo"),
                data_dir: PathBuf::from("/etc/mihomo"),
                config_path: PathBuf::from("/etc/mihomo/config.yaml"),
            },
            starts_at_boot: false,
            unit_name: unit.to_owned().try_into().unwrap(),
        }
    }

    #[test]
    fn unit_changes_can_be_cancelled_before_mutation_and_keep_the_guard_afterwards() -> Result<()> {
        let _lock = SIGINT_TEST_LOCK.lock().unwrap();
        let service = Service {
            config: config("mihomo-tui.service"),
            privilege: Privilege::Root,
            api: crate::config::default_config()?.mihomo,
        };
        let guard = SigintGuard::install()?;
        let result = service.prepare_change(&guard, || {
            // SAFETY: the guard is active and raise targets the calling thread.
            assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
            Ok(())
        });
        assert!(matches!(result, Err(BackendError::Cancelled)));

        drop(guard);
        let guard = SigintGuard::install()?;
        service.prepare_change(&guard, || Ok(()))?;
        assert!(!guard.interrupted());
        // SAFETY: the caller's guard still handles SIGINT on this thread.
        assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
        assert!(guard.interrupted());
        Ok(())
    }

    #[test]
    fn unit_ownership_and_overwrite_policy() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let file = directory.path().join("unit");
        let link = directory.path().join("link");
        fs::write(&file, "")?;
        std::os::unix::fs::symlink(&file, &link)?;
        let regular = unit_file_type(&file)?;
        let symlink = unit_file_type(&link)?;
        let config = config("mihomo-tui.service");
        let expected = Path::new("/etc/systemd/system/mihomo-tui.service");
        let foreign = Path::new("/usr/lib/systemd/system/mihomo-tui.service");
        let cases = [
            ("loaded", MANAGED_BY, expected, Some(false), true),
            ("loaded", "Custom proxy (managed by mihomo-tui) v2", expected, Some(false), true),
            ("loaded", "Mihomo Core", expected, Some(false), false),
            ("loaded", MANAGED_BY, foreign, Some(false), false),
            ("loaded", MANAGED_BY, expected, Some(true), false),
            ("loaded", MANAGED_BY, expected, None, false),
            ("not-found", MANAGED_BY, expected, Some(false), false),
        ];
        for (state, description, path, reload, managed) in cases {
            let status = UnitProperties {
                load_state: state.into(),
                description: description.into(),
                fragment_path: path.display().to_string(),
                need_daemon_reload: reload,
                ..Default::default()
            }
            .service_status(&config);
            assert_eq!(status.managed, managed, "{status:?}");
            assert_eq!(
                check_replacement(&status, regular, InstallOptions::default()).is_ok(),
                managed,
                "{status:?}"
            );
            assert!(check_replacement(&status, symlink, InstallOptions::default()).is_err());
            let force = InstallOptions { force: true };
            check_replacement(&status, regular, force)?;
            check_replacement(&status, symlink, force)?;
            check_replacement(&status, None, force)?;
            assert_eq!(
                check_replacement(&status, None, InstallOptions::default()).is_ok(),
                !status.installed
            );
        }
        let absent = UnitProperties { load_state: "not-found".into(), ..Default::default() }
            .service_status(&config);
        assert!(!absent.installed);
        assert_eq!(absent.loaded, None);
        assert_eq!(absent.starts_at_boot, None);
        assert_eq!(absent.unit_path, None);
        assert_eq!(absent.paths_warning(), None);
        check_replacement(&absent, None, InstallOptions::default())?;
        let directory_type = unit_file_type(directory.path())?;
        assert!(
            check_replacement(&absent, directory_type, InstallOptions { force: true }).is_err()
        );
        Ok(())
    }
}
