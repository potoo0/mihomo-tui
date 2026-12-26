use std::fmt;

use anyhow::{Error, ensure};
use serde::Deserialize;

const MAX_LEN: usize = 255;

/// A concrete systemd service name, including the `.service` suffix.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema), schemars(inline, !try_from))]
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(try_from = "String")]
pub struct UnitName(
    #[cfg_attr(
        feature = "schema",
        schemars(
            length(max = MAX_LEN),
            regex(pattern = r"^[a-zA-Z0-9_][a-zA-Z0-9_.:-]*(@[a-zA-Z0-9_@.:-]+)?\.service$")
        )
    )]
    String,
);

impl TryFrom<String> for UnitName {
    type Error = Error;

    fn try_from(unit: String) -> Result<Self, Self::Error> {
        ensure!(!unit.is_empty(), "`manage.unit` cannot be empty");
        ensure!(unit.len() <= MAX_LEN, "`manage.unit` is longer than {MAX_LEN} characters");
        ensure!(unit.ends_with(".service"), "`manage.unit` must end with `.service`, got {unit:?}");
        ensure!(
            unit.starts_with(
                |character: char| character.is_ascii_alphanumeric() || character == '_'
            ),
            "`manage.unit` must start with a letter, digit or `_`, got {unit:?}"
        );
        ensure!(
            unit.chars().all(|character| character.is_ascii_alphanumeric()
                || matches!(character, '-' | '_' | '.' | '@' | ':')),
            "`manage.unit` contains unsupported characters, got {unit:?}"
        );
        ensure!(
            !matches!(unit.split_once('@'), Some((_, ".service"))),
            "`manage.unit` requires an instance name after `@`, got {unit:?}"
        );
        Ok(Self(unit))
    }
}

impl Default for UnitName {
    fn default() -> Self {
        Self("mihomo-tui.service".to_owned())
    }
}

impl AsRef<str> for UnitName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for UnitName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::UnitName;

    #[test]
    fn unit_names_must_be_concrete_service_names() {
        for unit in [
            "mihomo.service",
            "mihomo-tui.service",
            "my_core@1.service",
            "proxy:local.service",
            "my_core@dev:1.service",
            "core@dev@.service",
        ] {
            UnitName::try_from(unit.to_owned()).unwrap();
        }
        for unit in [
            "",
            "mihomo",
            "mihomo@.service",
            "mihomo+dev.service",
            "@dev.service",
            "../mihomo.service",
            "-mihomo.service",
            "mihomo service",
            "mihomo.service/",
            "mihomo\n.service",
        ] {
            assert!(UnitName::try_from(unit.to_owned()).is_err(), "accepted {unit:?}");
        }
    }

    #[test]
    fn length_limit_includes_the_service_suffix() {
        let valid = format!("{}.service", "a".repeat(247));
        assert!(UnitName::try_from(valid.clone()).is_ok());
        assert!(UnitName::try_from(format!("a{valid}")).is_err());
    }
}
