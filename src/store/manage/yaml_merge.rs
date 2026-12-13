use yaml_serde::mapping::Index;
use yaml_serde::{Mapping, Value};

fn merge_sources(value: Option<&Value>) -> impl Iterator<Item = &Mapping> {
    match value {
        Some(Value::Sequence(sources)) => sources.as_slice(),
        Some(source) => std::slice::from_ref(source),
        None => &[],
    }
    .iter()
    .filter_map(Value::as_mapping)
}

/// Looks up a field using YAML merge-key precedence, without changing the mapping.
pub(super) fn get(mapping: &Mapping, key: impl Index + Copy) -> Option<&Value> {
    mapping
        .get(key)
        .or_else(|| merge_sources(mapping.get("<<")).find_map(|source| get(source, key)))
}

/// Copies an inherited field into the mapping when it needs to be edited.
pub(super) fn get_mut<'a>(mapping: &'a mut Mapping, key: &str) -> Option<&'a mut Value> {
    if !mapping.contains_key(key) {
        let inherited = get(mapping, key)?.clone();
        mapping.insert(Value::String(key.to_owned()), inherited);
    }
    mapping.get_mut(key)
}

/// Resolves only the immediate keys of a mapping being applied as an override.
pub(super) fn into_fields(mut mapping: Mapping) -> Mapping {
    let inherited = mapping.shift_remove("<<");
    for source in merge_sources(inherited.as_ref()) {
        insert_defaults(&mut mapping, source);
    }
    mapping
}

fn insert_defaults(target: &mut Mapping, source: &Mapping) {
    for (key, value) in source {
        if key.as_str() != Some("<<") && !target.contains_key(key) {
            target.insert(key.clone(), value.clone());
        }
    }
    for inherited in merge_sources(source.get("<<")) {
        insert_defaults(target, inherited);
    }
}
