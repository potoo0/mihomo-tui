use schemars::{Schema, SchemaGenerator, json_schema};
use strum::IntoEnumIterator;

use super::ConnectionsUiConfig;
use crate::components::TABS;
use crate::i18n::Language;

#[cfg(core_manage)]
pub fn endpoint(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Mihomo controller URL, unix: socket path, or Windows named pipe.",
        "type": "string",
        "pattern": r"^(https?://[^/\s]+|unix:.+|\\\\\.\\pipe\\.+)",
        "examples": ["http://127.0.0.1:9093", "unix:/run/mihomo.sock", r"\\.\pipe\mihomo"]
    })
}

#[cfg(not(core_manage))]
pub fn endpoint(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Mihomo controller URL or unix: socket path.",
        "type": "string",
        "pattern": r"^(https?://[^/\s]+|unix:.+)",
        "examples": ["http://127.0.0.1:9093", "unix:/run/mihomo.sock"]
    })
}

#[cfg(core_manage)]
pub fn mirrors(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": "array",
        "items": { "type": "string", "pattern": "^https://[^/?#]+[^?#]*$" }
    })
}

pub fn language(_: &mut SchemaGenerator) -> Schema {
    let codes: Vec<_> = Language::iter().map(Language::code).collect();
    json_schema!({ "anyOf": [{ "enum": codes }, { "type": "null" }] })
}

pub fn startup_tab(_: &mut SchemaGenerator) -> Schema {
    let names = TABS.iter().flat_map(|id| std::iter::once(id.full_name()).chain(id.short_name()));
    json_schema!({ "anyOf": [choices(names), { "type": "null" }] })
}

fn choices(names: impl Iterator<Item = &'static str>) -> Schema {
    let names: Vec<_> = names.collect();
    // The schema lists canonical names only; matching at runtime is case-insensitive.
    json_schema!({ "type": "string", "enum": names })
}

fn column_name() -> Schema {
    choices(ConnectionsUiConfig::configurable_connection_cols().into_iter().map(|(_, name)| name))
}

pub fn columns(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": ["array", "null"], "minItems": 1, "uniqueItems": true, "items": column_name()
    })
}

pub fn column_widths(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": ["object", "null"],
        "propertyNames": column_name(),
        "additionalProperties": { "type": "integer", "minimum": 1, "maximum": u16::MAX }
    })
}

pub fn sort_field(_: &mut SchemaGenerator) -> Schema {
    choices(ConnectionsUiConfig::sortable_connection_cols().into_iter().map(|(_, name)| name))
}
