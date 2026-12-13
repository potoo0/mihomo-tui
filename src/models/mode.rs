use serde::{Deserialize, Serialize};
use strum::{EnumIter, IntoStaticStr};

/// Mihomo `mode`: how the Core routes connections.
#[derive(Debug, Clone, Copy, PartialEq, EnumIter, IntoStaticStr, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[strum(const_into_str, serialize_all = "lowercase")]
pub enum TunnelMode {
    /// Matches connections against `rules`, the Mihomo default.
    Rule,
    /// Routes everything through the proxy selected in the `GLOBAL` group.
    Global,
    /// Connects to everything directly.
    Direct,
}

/// Mihomo `find-process-mode`: whether the Core looks up the process of a connection.
#[derive(Debug, Clone, Copy, PartialEq, EnumIter, IntoStaticStr, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[strum(const_into_str, serialize_all = "lowercase")]
pub enum FindProcessMode {
    /// Matches every connection, at the cost of memory and startup time.
    Always,
    /// Lets Mihomo decide, the default.
    Strict,
    /// Never matches, recommended on routers.
    Off,
}

#[cfg(test)]
mod tests {
    use anyhow::Result;
    use serde::de::DeserializeOwned;
    use strum::IntoEnumIterator;

    use super::*;

    fn assert_yaml_names<T>(names: &[&str], into_str: fn(&T) -> &'static str) -> Result<()>
    where
        T: DeserializeOwned + Serialize + IntoEnumIterator,
    {
        for (variant, &name) in T::iter().zip(names) {
            assert_eq!(into_str(&variant), name);
            let value = yaml_serde::to_value(variant)?;
            assert_eq!(value.as_str(), Some(name));
            assert_eq!(yaml_serde::to_value(yaml_serde::from_str::<T>(name)?)?, value);
        }
        assert_eq!(T::iter().count(), names.len());
        Ok(())
    }

    #[test]
    fn variants_round_trip_through_yaml_as_their_lowercase_names() -> Result<()> {
        assert_yaml_names::<TunnelMode>(&["rule", "global", "direct"], TunnelMode::into_str)?;
        assert_yaml_names::<FindProcessMode>(
            &["always", "strict", "off"],
            FindProcessMode::into_str,
        )?;
        Ok(())
    }
}
