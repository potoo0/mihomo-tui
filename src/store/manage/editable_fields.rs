use std::borrow::Cow;

pub struct EditableField<C> {
    pub key: &'static str,
    pub display: for<'a> fn(&'a C) -> Option<Cow<'a, str>>,
    pub edit: FieldEdit<C>,
}

pub enum FieldEdit<C> {
    Toggle(fn(&mut C)),
    Text { error_key: Option<&'static str>, set_text: fn(&mut C, &str) -> Result<(), InputError> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputError {
    InvalidPort,
}

impl InputError {
    pub fn message_key(self) -> &'static str {
        match self {
            Self::InvalidPort => "overrides.invalid_mixed_port",
        }
    }
}

pub trait EditableValue {
    fn display(&self) -> Option<Cow<'_, str>>;
}

pub trait ToggleValue {
    fn toggle(&mut self);
}

/// A value the Fields tab cycles through with Space: `Inherit`, each variant
/// in order, then back to `Inherit`.
pub trait Cycle: Copy + PartialEq {
    /// The variants in cycle order.
    fn variants() -> impl Iterator<Item = Self>;
    /// The text shown for an override set to this value.
    fn label(&self) -> &'static str;
}

pub trait TextValue {
    /// Updates the field after validating the input.
    fn set_text(&mut self, text: &str) -> Result<(), InputError>;
}

#[cfg(test)]
mod tests {
    use anyhow::Result;
    use editable_fields_derive::EditableFields;
    use serde::{Deserialize, Serialize};
    use yaml_serde::Mapping;

    use super::*;
    use crate::store::manage::overrides::OverrideValue;
    use crate::utils::validation::Port;

    #[test]
    fn editable_fields_use_serde_keys_and_preserve_typed_editing() -> Result<()> {
        #[derive(Default, Deserialize, Serialize)]
        struct PlainText(String);

        impl EditableValue for PlainText {
            fn display(&self) -> Option<Cow<'_, str>> {
                Some(Cow::Borrowed(&self.0))
            }
        }

        impl TextValue for PlainText {
            fn set_text(&mut self, text: &str) -> Result<(), InputError> {
                text.clone_into(&mut self.0);
                Ok(())
            }
        }

        fn is_inherit(value: &OverrideValue<bool>) -> bool {
            matches!(value, OverrideValue::Inherit)
        }

        #[derive(Default, Deserialize, Serialize, EditableFields)]
        #[serde(default, rename_all = "kebab-case")]
        struct Config {
            #[editable]
            #[serde(skip_serializing_if = "is_inherit")]
            tcp_concurrent: OverrideValue<bool>,
            #[serde(rename(serialize = "output-port", deserialize = "input-port"))]
            #[editable(text, error_key = "custom.port")]
            port: OverrideValue<Port>,
            #[editable(text)]
            plain_text: PlainText,
            uneditable: OverrideValue<bool>,
            #[serde(skip_serializing)]
            read_only: String,
            #[serde(skip_deserializing)]
            generated: String,
            #[serde(flatten)]
            extra: Mapping,
        }

        let mut config: Config =
            yaml_serde::from_str("input-port: 7890\nread-only: retained\ncustom-key: true")?;
        let fields = Config::EDITABLE_FIELDS;
        let keys: Vec<_> = fields.iter().map(|field| field.key).collect();
        assert_eq!(keys, ["tcp-concurrent", "output-port", "plain-text"]);
        assert_eq!(config.read_only, "retained");
        assert!((fields[0].display)(&config).is_none());
        let before = yaml_serde::to_value(&config)?;
        assert!(before.get("tcp-concurrent").is_none());
        assert_eq!(before["output-port"].as_u64(), Some(7890));

        let FieldEdit::Toggle(toggle) = fields[0].edit else {
            panic!("expected a boolean toggle");
        };
        toggle(&mut config);
        assert_eq!((fields[0].display)(&config).as_deref(), Some("true"));

        let FieldEdit::Text { error_key, set_text } = fields[1].edit else {
            panic!("expected a port input");
        };
        assert_eq!(error_key, Some("custom.port"));
        assert_eq!(set_text(&mut config, "70000"), Err(InputError::InvalidPort));
        assert_eq!(config.port, OverrideValue::Value("7890".parse()?));
        assert_eq!(set_text(&mut config, "1080"), Ok(()));

        let FieldEdit::Text { error_key, set_text } = fields[2].edit else {
            panic!("expected a text input without a custom error key");
        };
        assert_eq!(error_key, None);
        assert_eq!(set_text(&mut config, "Example"), Ok(()));
        let after = yaml_serde::to_value(&config)?;
        assert_eq!(after["tcp-concurrent"].as_bool(), Some(true));
        assert_eq!(after["output-port"].as_u64(), Some(1080));
        assert_eq!(after["plain-text"].as_str(), Some("Example"));
        assert_eq!(after["custom-key"].as_bool(), Some(true));
        Ok(())
    }
}
