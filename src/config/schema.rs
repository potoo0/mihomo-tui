use std::collections::BTreeMap;
#[cfg(core_manage)]
use std::fmt;
use std::num::{NonZeroU16, NonZeroUsize};
use std::path::{Path, PathBuf};

#[cfg(core_manage)]
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::i18n::Language;
#[cfg(core_manage)]
use crate::mihomo::{DirectConfig, MihomoPaths, ServiceConfig};
use crate::models::sort::{ProxySortField, SortDir};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Config {
    pub mihomo_api: MihomoApiEndpoint,
    pub mihomo_secret: Option<String>,
    pub mihomo_config_schema: Option<String>,
    #[cfg(core_manage)]
    pub manage: Option<ManageConfig>,
    #[serde(default = "default_mihomo_repo")]
    pub mihomo_repo: String,
    #[cfg(core_manage)]
    #[serde(default)]
    pub github_mirrors: Vec<GithubMirror>,

    pub log_file: Option<String>,

    /// Log filtering directives compatible with `tracing_subscriber::EnvFilter`.
    /// This field accepts the same syntax as `RUST_LOG`, for example:
    ///
    /// - `"info"` — set the global log level
    /// - `"info,mihomo_tui=trace"` — global `info`, override `mihomo_tui` to `trace`
    /// - `"mihomo_tui::api=debug"` — enable logs only for a specific module
    pub log_level: Option<String>,

    /// Load and save runtime UI/proxy settings in the sidecar file.
    #[serde(default = "default_runtime_config")]
    pub runtime_config: bool,

    pub ui: Option<UiConfig>,

    #[serde(default)]
    pub proxy_setting: ProxySetting,

    #[serde(default)]
    pub buffer: BufferConfig,
}

#[cfg(core_manage)]
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "mode", rename_all = "kebab-case")]
pub enum ManageConfig {
    Direct(DirectConfig),
    Service(ServiceConfig),
}

#[cfg(core_manage)]
impl ManageConfig {
    pub fn paths(&self) -> &MihomoPaths {
        match self {
            Self::Direct(direct) => &direct.paths,
            Self::Service(service) => &service.paths,
        }
    }

    pub fn resolve_relative_to(&mut self, base: &Path) -> Result<()> {
        let paths = match self {
            Self::Direct(direct) => &mut direct.paths,
            Self::Service(service) => &mut service.paths,
        };
        paths.resolve_relative_to(base)
    }
}

#[cfg(core_manage)]
#[derive(Clone, Deserialize)]
#[serde(try_from = "Url")]
pub struct GithubMirror(Url);

#[cfg(core_manage)]
impl TryFrom<Url> for GithubMirror {
    type Error = anyhow::Error;

    fn try_from(url: Url) -> Result<Self> {
        ensure!(
            url.scheme() == "https" && url.query().is_none() && url.fragment().is_none(),
            "github-mirrors must contain HTTPS prefixes without queries or fragments"
        );
        Ok(Self(url))
    }
}

// Only print the origin to avoid exposing credentials from the mirror URL.
#[cfg(core_manage)]
impl fmt::Debug for GithubMirror {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("GithubMirror").field(&self.0.origin().ascii_serialization()).finish()
    }
}

#[cfg(core_manage)]
impl GithubMirror {
    pub fn download_url(&self, origin: &Url) -> Url {
        let mut url = self.0.clone();
        let prefix = self.0.path().trim_end_matches('/');
        url.set_path(&format!("{prefix}/{origin}"));
        url
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MihomoApiEndpoint {
    Http(Url),
    UnixSocket(PathBuf),
    WindowsNamedPipe(String),
}

impl MihomoApiEndpoint {
    pub fn resolve_relative_to(&mut self, base: &Path) {
        if let Self::UnixSocket(path) = self
            && path.is_relative()
        {
            *path = base.join(&*path);
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct UiConfig {
    /// UI language; stable identifiers remain English.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub startup_tab: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connections: Option<ConnectionsUiConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_detail: Option<ProxyDetailUiConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_provider_detail: Option<ProxyDetailUiConfig>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct ConnectionsUiConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<ConnectionsSortConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column_widths: Option<BTreeMap<String, NonZeroU16>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_ip_alias: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct ConnectionsSortConfig {
    pub field: String,

    #[serde(default)]
    pub dir: SortDir,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct ProxyDetailUiConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<ProxySortConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card_width: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct ProxySortConfig {
    pub field: ProxySortField,

    #[serde(default = "default_proxy_detail_sort_dir")]
    pub dir: SortDir,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct ProxySetting {
    pub test_url: String,
    pub test_timeout: NonZeroUsize,
    pub latency_threshold: LatencyThreshold,
    pub auto_terminate_connections: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatencyThreshold {
    pub medium: u64,
    pub high: u64,
}

impl LatencyThreshold {
    pub const fn as_tuple(self) -> (u64, u64) {
        (self.medium, self.high)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct BufferConfig {
    pub overview: OverviewBufferConfig,
    pub connections: NonZeroUsize,
    pub logs: NonZeroUsize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct OverviewBufferConfig {
    pub memory: NonZeroUsize,
    pub traffic: NonZeroUsize,
}

impl Default for LatencyThreshold {
    fn default() -> Self {
        Self { medium: 500, high: 1000 }
    }
}

impl Default for ProxySetting {
    fn default() -> Self {
        Self {
            test_url: "https://www.gstatic.com/generate_204".into(),
            test_timeout: NonZeroUsize::new(5000).unwrap(),
            latency_threshold: LatencyThreshold::default(),
            auto_terminate_connections: false,
        }
    }
}

impl Default for BufferConfig {
    fn default() -> Self {
        BufferConfig {
            overview: Default::default(),
            connections: NonZeroUsize::new(500).unwrap(),
            logs: NonZeroUsize::new(500).unwrap(),
        }
    }
}

impl Default for OverviewBufferConfig {
    fn default() -> Self {
        OverviewBufferConfig {
            memory: NonZeroUsize::new(100).unwrap(),
            traffic: NonZeroUsize::new(100).unwrap(),
        }
    }
}

fn default_runtime_config() -> bool {
    true
}

fn default_proxy_detail_sort_dir() -> SortDir {
    SortDir::Asc
}

pub fn default_mihomo_repo() -> String {
    "MetaCubeX/mihomo".to_owned()
}
