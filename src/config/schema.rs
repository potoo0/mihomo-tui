use std::collections::BTreeMap;
#[cfg(core_manage)]
use std::fmt;
use std::num::{NonZeroU16, NonZeroUsize};
use std::path::{Path, PathBuf};

#[cfg(core_manage)]
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use url::Url;

#[cfg(feature = "schema")]
use super::json_schema;
use crate::i18n::Language;
#[cfg(core_manage)]
use crate::mihomo::{DirectConfig, MihomoPaths, ServiceConfig};
use crate::models::sort::{ProxySortField, SortDir};

/// Mihomo TUI configuration.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Config {
    #[serde(flatten)]
    pub mihomo: MihomoApiConfig,
    /// Path to the JSON schema used by the Core configuration editor.
    pub mihomo_config_schema: Option<String>,
    /// Local Core management settings. Unavailable on Android.
    #[cfg(core_manage)]
    pub manage: Option<ManageConfig>,
    /// GitHub repository used to check for Mihomo releases.
    #[serde(default = "default_mihomo_repo")]
    pub mihomo_repo: String,
    /// HTTPS prefixes for Core downloads. Unavailable on Android.
    #[cfg(core_manage)]
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(schema_with = "json_schema::mirrors"))]
    pub github_mirrors: Vec<GithubMirror>,

    /// Path to the TUI log file.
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

/// Mihomo controller access settings.
///
/// Flattened into [`Config`], so `mihomo-api` and `mihomo-secret` stay at the top level of the
/// configuration file and existing files keep working.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Deserialize)]
pub struct MihomoApiConfig {
    #[cfg_attr(feature = "schema", schemars(schema_with = "json_schema::endpoint"))]
    #[serde(rename = "mihomo-api")]
    pub endpoint: MihomoApiEndpoint,
    /// Secret for HTTP and HTTPS connections.
    #[serde(rename = "mihomo-secret")]
    pub secret: Option<String>,
}

impl MihomoApiConfig {
    pub fn resolve_relative_to(&mut self, base: &Path) {
        self.endpoint.resolve_relative_to(base);
    }
}

#[cfg(core_manage)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct UiConfig {
    /// UI language; stable identifiers remain English.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(default, schema_with = "json_schema::language"))]
    pub language: Option<Language>,
    /// Initial tab, Overview when unset. Full names and abbreviations are case-insensitive.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(default, schema_with = "json_schema::startup_tab"))]
    pub startup_tab: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connections: Option<ConnectionsUiConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_detail: Option<ProxyDetailUiConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_provider_detail: Option<ProxyDetailUiConfig>,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct ConnectionsUiConfig {
    /// Connection columns in display order. Names are case-insensitive.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(default, schema_with = "json_schema::columns"))]
    pub columns: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<ConnectionsSortConfig>,
    /// Fixed widths keyed by connection column name.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(default, schema_with = "json_schema::column_widths"))]
    pub column_widths: Option<BTreeMap<String, NonZeroU16>>,
    /// Display names keyed by source IP address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_ip_alias: Option<BTreeMap<String, String>>,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct ConnectionsSortConfig {
    /// Sortable connection column name.
    #[cfg_attr(feature = "schema", schemars(schema_with = "json_schema::sort_field"))]
    pub field: String,

    #[serde(default)]
    pub dir: SortDir,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct ProxyDetailUiConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<ProxySortConfig>,
    /// Minimum card width in terminal columns.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(range(min = crate::components::MIN_CARD_WIDTH)))]
    pub card_width: Option<u16>,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct ProxySortConfig {
    pub field: ProxySortField,

    #[serde(default = "default_proxy_detail_sort_dir")]
    pub dir: SortDir,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct ProxySetting {
    /// HTTP or HTTPS URL for latency tests.
    #[cfg_attr(feature = "schema", schemars(regex(pattern = "^https?://")))]
    pub test_url: String,
    /// Latency test timeout in milliseconds.
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 60000)))]
    pub test_timeout: NonZeroUsize,
    /// Medium and high thresholds in milliseconds. The first must be smaller.
    #[cfg_attr(
        feature = "schema",
        schemars(with = "String", regex(pattern = r"^\s*0*[1-9][0-9]*\s*,\s*0*[1-9][0-9]*\s*$"))
    )]
    pub latency_threshold: LatencyThreshold,
    /// Terminate related connections after switching a proxy.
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

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema, Serialize))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct BufferConfig {
    pub overview: OverviewBufferConfig,
    pub connections: NonZeroUsize,
    pub logs: NonZeroUsize,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema, Serialize))]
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
