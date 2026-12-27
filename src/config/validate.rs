use std::collections::{BTreeMap, HashMap};
use std::num::{NonZeroU16, NonZeroUsize};

use anyhow::{Result, bail};
use thiserror::Error;
use url::Url;

use crate::components::{ComponentId, MIN_CARD_WIDTH, TABS};
use crate::config::{
    Config, ConnectionsSortConfig, ConnectionsUiConfig, LatencyThreshold, ProxySetting,
};
use crate::models::sort::SortSpec;
use crate::store::connections::{ALIVE_COLUMN_INDEX, CONNECTION_COLS};

impl Config {
    /// Initial tab on launch; defaults to `Overview` when not configured.
    pub fn startup_tab(&self) -> ComponentId {
        self.ui
            .as_ref()
            .and_then(|ui| ui.startup_tab.as_deref())
            .and_then(|tab| tab.parse::<ComponentId>().ok())
            .unwrap_or_default()
    }

    pub fn validate(&self) -> Result<()> {
        match &self.mihomo.endpoint {
            #[cfg(not(unix))]
            crate::config::MihomoApiEndpoint::UnixSocket(_) => {
                bail!("Unix socket mihomo API is not supported on this platform");
            }
            #[cfg(not(windows))]
            crate::config::MihomoApiEndpoint::WindowsNamedPipe(_) => {
                bail!("Windows named pipe mihomo API is not supported on this platform");
            }
            _ => {}
        }
        self.proxy_setting.validate()?;
        if let Some(startup_tab) = self.ui.as_ref().and_then(|ui| ui.startup_tab.as_ref())
            && startup_tab.parse::<ComponentId>().is_err()
        {
            bail!(
                "`ui.startup-tab` must be one of [{}], got {:?}",
                TABS.iter().map(|id| id.full_name()).collect::<Vec<_>>().join(", "),
                startup_tab
            );
        }
        if let Some(connections) = self.ui.as_ref().and_then(|ui| ui.connections.as_ref()) {
            connections.validate()?;
        }
        if let Some(width) = self
            .ui
            .as_ref()
            .and_then(|ui| ui.proxy_detail.as_ref())
            .and_then(|detail| detail.card_width)
            && width < MIN_CARD_WIDTH
        {
            bail!("`ui.proxy-detail.card-width` must be at least {MIN_CARD_WIDTH}, got {width}");
        }
        if let Some(width) = self
            .ui
            .as_ref()
            .and_then(|ui| ui.proxy_provider_detail.as_ref())
            .and_then(|detail| detail.card_width)
            && width < MIN_CARD_WIDTH
        {
            bail!(
                "`ui.proxy-provider-detail.card-width` must be at least {MIN_CARD_WIDTH}, got {width}"
            );
        }
        Ok(())
    }
}

impl ConnectionsUiConfig {
    pub fn validate(&self) -> Result<()> {
        if let Some(columns) = &self.columns {
            Self::parse_connections_columns(columns)?;
        }
        if let Some(sort) = &self.sort {
            Self::parse_connections_sort(sort)?;
        }
        if let Some(column_widths) = &self.column_widths {
            Self::parse_connections_column_widths(column_widths)?;
        }
        Ok(())
    }

    pub fn parse_connections_sort(raw: &ConnectionsSortConfig) -> Result<SortSpec> {
        let sortable_cols = Self::sortable_connection_cols();
        let Some(col) = Self::find_index_ignore_case(&sortable_cols, &raw.field) else {
            bail!(
                "`ui.connections.sort.field` must be one of [{}], got {:?}",
                Self::join_connection_col_titles(&sortable_cols),
                raw.field
            );
        };

        Ok(SortSpec { col, dir: raw.dir })
    }

    pub fn parse_connections_columns(raw: &[String]) -> Result<Vec<usize>> {
        let configurable_cols = Self::configurable_connection_cols();
        if raw.is_empty() {
            bail!(
                "`ui.connections.columns` cannot be empty, must be one of [{}]",
                Self::join_connection_col_titles(&configurable_cols)
            );
        }

        let mut cols = Vec::with_capacity(raw.len());
        for field in raw {
            let Some(col) = Self::find_index_ignore_case(&configurable_cols, field) else {
                bail!(
                    "`ui.connections.columns` values must be one of [{}], got {:?}",
                    Self::join_connection_col_titles(&configurable_cols),
                    field
                );
            };

            if cols.contains(&col) {
                bail!("duplicate `ui.connections.columns` value: {:?}", field);
            }
            cols.push(col);
        }

        Ok(cols)
    }

    pub fn parse_connections_column_widths(
        raw: &BTreeMap<String, NonZeroU16>,
    ) -> Result<HashMap<usize, u16>> {
        let configurable_cols = Self::configurable_connection_cols();
        let mut widths = HashMap::with_capacity(raw.len());
        for (field, width) in raw {
            let Some(col) = Self::find_index_ignore_case(&configurable_cols, field) else {
                bail!(
                    "`ui.connections.column-widths` keys must be one of [{}], got {:?}",
                    Self::join_connection_col_titles(&configurable_cols),
                    field
                );
            };

            if widths.insert(col, width.get()).is_some() {
                bail!("duplicate `ui.connections.column-widths` key: {:?}", field);
            }
        }

        Ok(widths)
    }

    fn find_index_ignore_case(items: &[(usize, &'static str)], name: &str) -> Option<usize> {
        items.iter().find(|(_, title)| title.eq_ignore_ascii_case(name)).map(|(idx, _)| *idx)
    }

    pub fn sortable_connection_cols() -> Vec<(usize, &'static str)> {
        CONNECTION_COLS
            .iter()
            .enumerate()
            .filter(|(idx, _)| *idx != ALIVE_COLUMN_INDEX)
            .filter(|(_, def)| def.col.sortable)
            .map(|(idx, def)| (idx, def.col.title))
            .collect::<Vec<_>>()
    }

    pub fn configurable_connection_cols() -> Vec<(usize, &'static str)> {
        CONNECTION_COLS
            .iter()
            .enumerate()
            .filter(|(idx, _)| *idx != ALIVE_COLUMN_INDEX)
            .map(|(idx, def)| (idx, def.col.title))
            .collect::<Vec<_>>()
    }

    fn join_connection_col_titles(cols: &[(usize, &'static str)]) -> String {
        cols.iter().map(|(_, title)| *title).collect::<Vec<_>>().join(", ")
    }
}

/// A proxy-setting validation failure.
///
/// `Display` keeps the stable English message for config validation, while
/// [`Self::message_key`] provides the localized text for the settings popup.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProxySettingError {
    #[error("URL cannot be empty")]
    EmptyUrl,
    #[error("URL must start with http:// or https://")]
    UrlScheme,
    #[error("Invalid URL: {0}")]
    UrlInvalid(String),
    #[error("Timeout must be between 1 and 60000 milliseconds")]
    TimeoutRange,
    #[error("Threshold values must be valid positive numbers")]
    ThresholdZero,
    #[error("Threshold must satisfy medium < high")]
    ThresholdOrder,
}

impl ProxySettingError {
    /// Catalog key for the localized message.
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::EmptyUrl => "proxy_settings.url_empty",
            Self::UrlScheme => "proxy_settings.url_scheme",
            Self::UrlInvalid(_) => "proxy_settings.url_invalid",
            Self::TimeoutRange => "proxy_settings.timeout_range",
            Self::ThresholdZero => "proxy_settings.threshold_zero",
            Self::ThresholdOrder => "proxy_settings.threshold_order",
        }
    }
}

impl ProxySetting {
    pub fn validate(&self) -> Result<()> {
        Self::validate_test_url(&self.test_url)?;
        Self::validate_test_timeout(self.test_timeout)?;
        Self::validate_latency_threshold(self.latency_threshold)?;
        Ok(())
    }

    pub fn validate_test_url(value: &str) -> std::result::Result<(), ProxySettingError> {
        if value.is_empty() {
            return Err(ProxySettingError::EmptyUrl);
        }
        if !value.starts_with("http://") && !value.starts_with("https://") {
            return Err(ProxySettingError::UrlScheme);
        }

        Url::parse(value).map_err(|error| ProxySettingError::UrlInvalid(error.to_string()))?;
        Ok(())
    }

    pub fn validate_test_timeout(
        value: NonZeroUsize,
    ) -> std::result::Result<(), ProxySettingError> {
        if value.get() <= 60000 { Ok(()) } else { Err(ProxySettingError::TimeoutRange) }
    }

    pub fn validate_latency_threshold(
        value: LatencyThreshold,
    ) -> std::result::Result<(), ProxySettingError> {
        if value.medium == 0 || value.high == 0 {
            return Err(ProxySettingError::ThresholdZero);
        }
        if value.medium >= value.high {
            return Err(ProxySettingError::ThresholdOrder);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_latency_threshold_parse() {
        assert_eq!(
            "500,1000".parse::<LatencyThreshold>().unwrap(),
            LatencyThreshold { medium: 500, high: 1000 }
        );
    }

    #[test]
    fn test_latency_threshold_invalid_order() {
        let err =
            ProxySetting::validate_latency_threshold(LatencyThreshold { medium: 1000, high: 500 })
                .unwrap_err();
        assert!(err.to_string().contains("Threshold must satisfy medium < high"));
    }

    #[test]
    fn test_proxy_test_timeout_range() {
        assert!(ProxySetting::validate_test_timeout(NonZeroUsize::new(1).unwrap()).is_ok());
        assert!(ProxySetting::validate_test_timeout(NonZeroUsize::new(60000).unwrap()).is_ok());
        assert!(ProxySetting::validate_test_timeout(NonZeroUsize::new(60001).unwrap()).is_err());
    }
}
