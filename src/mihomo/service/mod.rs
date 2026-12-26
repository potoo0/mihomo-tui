use serde::Deserialize;

pub use self::status::ServiceStatus;
pub use self::unit_name::UnitName;
use super::MihomoPaths;

mod status;
mod unit_name;

cfg_select! {
    target_os = "linux" => {
        mod linux;
        pub use linux::Service;
    }
    _ => {
        mod unsupported;
        pub use unsupported::Service;
    }
}

/// A Mihomo installation managed as a system service.
///
/// The paths are flattened into the same keys as [`super::DirectConfig`], so `manage.*` keeps
/// one shape for every mode.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ServiceConfig {
    #[serde(flatten)]
    pub paths: MihomoPaths,
    /// Enable the unit at boot with `systemctl enable`; installing never starts it.
    #[serde(default)]
    pub starts_at_boot: bool,
    /// Systemd unit name, including the `.service` suffix.
    #[serde(rename = "unit", default)]
    pub unit_name: UnitName,
}

/// Options for [`super::ServiceBackend::install`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InstallOptions {
    /// Allow replacing a unit whose ownership could not be confirmed.
    pub force: bool,
}
