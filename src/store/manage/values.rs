use std::borrow::Cow;

use strum::IntoEnumIterator;

use crate::models::{FindProcessMode, LogLevel, TunnelMode};
use crate::store::manage::editable_fields::{
    Cycle, EditableValue, InputError, TextValue, ToggleValue,
};
use crate::store::manage::overrides::OverrideValue;
use crate::utils::validation::Port;

impl Cycle for bool {
    fn variants() -> impl Iterator<Item = Self> {
        [true, false].into_iter()
    }

    fn label(&self) -> &'static str {
        if *self { "true" } else { "false" }
    }
}

impl Cycle for LogLevel {
    fn variants() -> impl Iterator<Item = Self> {
        LogLevel::iter()
    }

    fn label(&self) -> &'static str {
        self.into_str()
    }
}

impl Cycle for TunnelMode {
    fn variants() -> impl Iterator<Item = Self> {
        TunnelMode::iter()
    }

    fn label(&self) -> &'static str {
        self.into_str()
    }
}

impl Cycle for FindProcessMode {
    fn variants() -> impl Iterator<Item = Self> {
        FindProcessMode::iter()
    }

    fn label(&self) -> &'static str {
        self.into_str()
    }
}

impl<T: Cycle> EditableValue for OverrideValue<T> {
    fn display(&self) -> Option<Cow<'_, str>> {
        self.display_with(|value| Cow::Borrowed(value.label()))
    }
}

impl<T: Cycle> ToggleValue for OverrideValue<T> {
    fn toggle(&mut self) {
        let mut variants = T::variants();
        let next = match *self {
            Self::Value(value) => variants.skip_while(|&candidate| candidate != value).nth(1),
            Self::Inherit | Self::Null => variants.next(),
        };
        *self = next.map_or(Self::Inherit, Self::Value);
    }
}

impl EditableValue for OverrideValue<Port> {
    fn display(&self) -> Option<Cow<'_, str>> {
        self.display_with(|port| port.get().to_string().into())
    }
}

impl TextValue for OverrideValue<Port> {
    fn set_text(&mut self, text: &str) -> Result<(), InputError> {
        let text = text.trim();
        *self = if text.is_empty() {
            Self::Inherit
        } else if text.eq_ignore_ascii_case("null") {
            // The field shows an explicit `null` from the YAML as it is written.
            Self::Null
        } else {
            Self::Value(text.parse().map_err(|_| InputError::InvalidPort)?)
        };
        Ok(())
    }
}

impl<T> OverrideValue<T> {
    fn display_with<'a>(
        &'a self,
        format: impl FnOnce(&'a T) -> Cow<'a, str>,
    ) -> Option<Cow<'a, str>> {
        match self {
            Self::Inherit => None,
            Self::Null => Some("null".into()),
            Self::Value(value) => Some(format(value)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Debug;

    use super::*;

    #[test]
    fn toggles_cycle_in_declaration_order() {
        fn assert_cycle<T: Cycle + Debug + IntoEnumIterator>() {
            let mut value = OverrideValue::Inherit;
            for variant in T::iter() {
                value.toggle();
                assert_eq!(value, OverrideValue::Value(variant));
            }
            value.toggle();
            assert_eq!(value, OverrideValue::Inherit);

            value = OverrideValue::Null;
            value.toggle();
            assert_eq!(Some(value), T::iter().next().map(OverrideValue::Value));
        }

        assert_cycle::<LogLevel>();
        assert_cycle::<TunnelMode>();
        assert_cycle::<FindProcessMode>();
    }

    #[test]
    fn bool_toggles_true_then_false_then_inherits() {
        let mut value = OverrideValue::<bool>::Inherit;
        value.toggle();
        assert_eq!(value.display().as_deref(), Some("true"));
        value.toggle();
        assert_eq!(value.display().as_deref(), Some("false"));
        value.toggle();
        assert_eq!(value, OverrideValue::Inherit);
        assert_eq!(value.display(), None);

        value = OverrideValue::Null;
        value.toggle();
        assert_eq!(value, OverrideValue::Value(true));
    }
}
