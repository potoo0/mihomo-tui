use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use zbus::{Connection, DeserializeDict, OwnedObjectPath, Type};

use super::template::MANAGED_BY;
use crate::mihomo::process::find_external;
use crate::mihomo::{CoreStatus, MihomoPaths, ServiceConfig, ServiceStatus};

const SYSTEMD: &str = "org.freedesktop.systemd1";

// ExecStart entries contain the executable, argv, ignore-failure flag, four timestamps,
// PID, exit code and status. Only argv is needed to parse Mihomo's arguments.
type ExecCommand = (String, Vec<String>, bool, u64, u64, u64, u64, u32, i32, i32);

#[derive(DeserializeDict, Type)]
#[cfg_attr(test, derive(Default))]
#[zbus(signature = "a{sv}", rename_all = "PascalCase")]
pub struct UnitProperties {
    pub load_state: String,
    pub active_state: String,
    pub unit_file_state: String,
    pub description: String,
    pub fragment_path: String,
    pub need_daemon_reload: Option<bool>,
    #[zbus(rename = "MainPID")]
    pub main_pid: u32,
    pub exec_start: Vec<ExecCommand>,
}

impl UnitProperties {
    pub async fn load(unit: &str) -> Result<Self> {
        let bus = Connection::system().await.context("Connect to the D-Bus system bus")?;
        // GetUnit would miss inactive services that systemd has unloaded.
        let reply = bus
            .call_method(
                Some(SYSTEMD),
                "/org/freedesktop/systemd1",
                Some("org.freedesktop.systemd1.Manager"),
                "LoadUnit",
                &unit,
            )
            .await
            .with_context(|| format!("Load systemd unit {unit}"))?;
        let path: OwnedObjectPath = reply.body().deserialize()?;
        // An empty interface requests both Unit and Service properties in one snapshot.
        let reply = bus
            .call_method(
                Some(SYSTEMD),
                path,
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &"",
            )
            .await
            .with_context(|| format!("Read systemd properties for {unit}"))?;
        reply.body().deserialize().with_context(|| format!("Decode systemd properties for {unit}"))
    }

    pub fn installed(&self) -> bool {
        self.load_state != "not-found"
    }

    fn is_running(&self) -> bool {
        matches!(self.active_state.as_str(), "active" | "activating" | "reloading" | "deactivating")
    }

    pub fn running_pid(&self) -> Option<u32> {
        (self.main_pid > 0 && self.is_running()).then_some(self.main_pid)
    }

    pub fn core_status(&self, core_path: &Path) -> Result<CoreStatus> {
        if let Some(pid) = self.running_pid() {
            return Ok(CoreStatus::Running(pid));
        }
        // A transitioning unit may have no MainPID yet. Do not report an external process.
        if self.is_running() {
            return Ok(CoreStatus::Stopped);
        }
        // The service is not running: report a Mihomo process started outside systemd.
        Ok(match find_external(core_path)? {
            Some(pid) => CoreStatus::Unmanaged(pid),
            None => CoreStatus::Stopped,
        })
    }

    pub fn service_status(self, config: &ServiceConfig) -> ServiceStatus {
        let installed = self.installed();
        let loaded = self.load_state == "loaded";
        let unit_path = (!self.fragment_path.is_empty()).then(|| PathBuf::from(self.fragment_path));
        // A stale or missing reload flag cannot confirm the identity of the file on disk.
        let managed = loaded
            && self.description.contains(MANAGED_BY)
            && unit_path.as_ref() == Some(&config.unit_path())
            && self.need_daemon_reload == Some(false);
        // A oneshot unit can have several commands with no unique set of Mihomo paths.
        let paths = match self.exec_start.as_slice() {
            [(_, argv, ..)] => MihomoPaths::try_from(argv.as_slice()).ok(),
            _ => None,
        };
        ServiceStatus {
            unit_name: config.unit_name.clone(),
            installed,
            loaded: installed.then_some(loaded),
            starts_at_boot: installed.then_some(self.unit_file_state == "enabled"),
            managed,
            unit_path,
            path_matches: paths.as_ref().map(|paths| paths.compare(&config.paths)),
            paths,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use zbus::{Message, Variant};

    use super::*;

    #[test]
    fn dbus_properties_preserve_argument_boundaries() -> Result<()> {
        let config = ServiceConfig {
            paths: MihomoPaths {
                core_path: "/opt/my core/mihomo".into(),
                data_dir: "/var/lib/my ; data".into(),
                config_path: "/etc/my config/a 'test'.yaml".into(),
            },
            starts_at_boot: true,
            unit_name: Default::default(),
        };
        let argv = vec![
            "/opt/my core/mihomo",
            "-d",
            "/var/lib/my ; data",
            "-f",
            "/etc/my config/a 'test'.yaml",
        ];
        let commands = vec![(argv[0], argv, false, 0u64, 0u64, 0u64, 0u64, 0u32, 0i32, 0i32)];
        let properties = HashMap::from([
            ("LoadState", Variant::from("loaded")),
            ("ActiveState", Variant::from("active")),
            ("UnitFileState", Variant::from("enabled")),
            ("Description", Variant::from(MANAGED_BY)),
            ("FragmentPath", Variant::from("/etc/systemd/system/mihomo-tui.service")),
            ("NeedDaemonReload", Variant::from(false)),
            ("MainPID", Variant::from(42u32)),
            ("ExecStart", Variant::from(commands)),
            ("Unrelated", Variant::from(7u32)),
        ]);
        let message = Message::method_call("/", "GetAll").build(&properties)?;
        let unit: UnitProperties = message.body().deserialize()?;
        assert_eq!(unit.running_pid(), Some(42));
        let status = unit.service_status(&config);
        assert!(status.managed);
        assert_eq!(status.starts_at_boot, Some(true));
        assert_eq!(status.paths.as_ref(), Some(&config.paths));
        assert_eq!(status.paths_match(), Some(true));
        assert_eq!(status.paths_warning(), None);

        // A stopped service still has an effective command line, even without a PID.
        let mut unit: UnitProperties = message.body().deserialize()?;
        unit.active_state = "inactive".into();
        unit.main_pid = 0;
        assert_eq!(unit.service_status(&config).paths_match(), Some(true));
        Ok(())
    }

    #[test]
    fn reload_requires_a_running_unit_with_a_positive_main_pid() -> Result<()> {
        let path = Path::new("/usr/bin/mihomo");
        for state in ["active", "activating", "reloading", "deactivating"] {
            for main_pid in [42, 0] {
                let unit =
                    UnitProperties { active_state: state.into(), main_pid, ..Default::default() };
                assert_eq!(unit.running_pid(), (main_pid > 0).then_some(main_pid));
                let core = unit.core_status(path)?;
                if main_pid > 0 {
                    assert!(matches!(core, CoreStatus::Running(42)));
                } else {
                    assert!(matches!(core, CoreStatus::Stopped));
                }
            }
        }
        for state in ["inactive", "failed", "maintenance"] {
            let unit =
                UnitProperties { active_state: state.into(), main_pid: 42, ..Default::default() };
            assert_eq!(unit.running_pid(), None);
        }
        Ok(())
    }
}
