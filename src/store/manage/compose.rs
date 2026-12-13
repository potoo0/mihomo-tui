use std::collections::HashSet;
use std::net::IpAddr;

use anyhow::{Context, Result, anyhow};
use yaml_serde::{Mapping, Value};

use super::overrides::{OverrideList, OverrideMetadata, PROXIES, PROXY_GROUPS, RULES};
use super::yaml_merge;

#[derive(Clone, Copy, Default)]
enum MergeRule {
    Shallow,
    Replace,
    #[default]
    Recursive,
}

const FIELD_MERGE_RULES: &[(&str, MergeRule)] =
    &[("dns", MergeRule::Shallow), ("tun", MergeRule::Shallow), ("hosts", MergeRule::Replace)];

/// Composes a source snapshot with override sets in Profile binding order.
pub fn compose_config(
    mut source: Mapping,
    overrides: impl IntoIterator<Item = OverrideMetadata>,
) -> Result<Mapping> {
    let mut rules = ListChanges::default();
    let mut proxies = ListChanges::default();
    let mut groups = ListChanges::default();
    for metadata in overrides {
        let fields = yaml_serde::to_value(metadata.overrides)
            .with_context(|| format!("Could not read fields for override {}", metadata.name))?;
        let Value::Mapping(fields) = fields else {
            anyhow::bail!("Override {} fields must be a mapping", metadata.name);
        };
        merge_fields(&mut source, fields);
        rules.extend(metadata.rules, Value::String);
        proxies.extend(metadata.proxies, Value::Mapping);
        groups.extend(metadata.proxy_groups, Value::Mapping);
    }

    rules.apply(&mut source, RULES, Value::as_str, |_| {})?;
    let mut removed_proxies = HashSet::new();
    proxies.apply(&mut source, PROXIES, object_name, |name| {
        removed_proxies.insert(name.to_owned());
    })?;
    groups.apply(&mut source, PROXY_GROUPS, object_name, |_| {})?;
    prune_proxy_references(&mut source, &mut removed_proxies);
    override_bind_address(&mut source);
    Ok(source)
}

fn override_bind_address(config: &mut Mapping) {
    if yaml_merge::get(config, "allow-lan").and_then(Value::as_bool) == Some(true)
        && yaml_merge::get(config, "bind-address")
            .and_then(Value::as_str)
            .is_some_and(is_loopback_bind_address)
    {
        config.insert("bind-address".into(), "*".into());
    }
}

fn is_loopback_bind_address(address: &str) -> bool {
    let address = address.trim();
    let address =
        address.strip_prefix('[').and_then(|inner| inner.strip_suffix(']')).unwrap_or(address);
    if address.eq_ignore_ascii_case("localhost")
        || address.parse::<IpAddr>().is_ok_and(|address| address.is_loopback())
    {
        return true;
    }

    // IPv4 also accepts shortened forms such as 127.1 and 127.0.1.
    let mut octets = address.split('.').map(str::parse::<u32>);
    if octets.next() != Some(Ok(127)) {
        return false;
    }
    match (octets.next(), octets.next(), octets.next(), octets.next()) {
        (Some(Ok(rest)), None, None, None) => rest <= 0x00ff_ffff,
        (Some(Ok(second)), Some(Ok(rest)), None, None) => second <= 0xff && rest <= 0xffff,
        (Some(Ok(second)), Some(Ok(third)), Some(Ok(fourth)), None) => {
            second <= 0xff && third <= 0xff && fourth <= 0xff
        }
        _ => false,
    }
}

// Apply the top-level field rules. Mapping merges preserve unmentioned keys and
// replace scalars, sequences, and null values as supplied by the override.
fn merge_fields(target: &mut Mapping, overrides: Mapping) {
    for (key, value) in yaml_merge::into_fields(overrides) {
        let rule = FIELD_MERGE_RULES
            .iter()
            .find_map(|&(field, rule)| (key.as_str() == Some(field)).then_some(rule))
            .unwrap_or_default();
        merge_field(target, key, value, rule);
    }
}

fn merge_field(target: &mut Mapping, key: Value, value: Value, rule: MergeRule) {
    match (rule, value) {
        (rule @ (MergeRule::Shallow | MergeRule::Recursive), Value::Mapping(fields)) => {
            if !target.contains_key(&key)
                && let Some(inherited) =
                    yaml_merge::get(target, &key).filter(|value| value.is_mapping())
            {
                target.insert(key.clone(), inherited.clone());
            }
            let Some(current) = target.get_mut(&key).and_then(Value::as_mapping_mut) else {
                target.insert(key, Value::Mapping(fields));
                return;
            };
            let fields = yaml_merge::into_fields(fields);
            if matches!(rule, MergeRule::Shallow) {
                current.extend(fields);
            } else {
                for (key, value) in fields {
                    merge_field(current, key, value, MergeRule::Recursive);
                }
            }
        }
        (_, value) => {
            target.insert(key, value);
        }
    }
}

#[derive(Default)]
struct ListChanges {
    prepend: Vec<Value>,
    append: Vec<Value>,
    delete: HashSet<String>,
}

impl ListChanges {
    fn extend<T>(&mut self, changes: OverrideList<T>, to_value: impl Fn(T) -> Value) {
        self.prepend.extend(changes.prepend.into_iter().map(&to_value));
        self.append.extend(changes.append.into_iter().map(to_value));
        self.delete.extend(changes.delete);
    }

    fn apply(
        self,
        source: &mut Mapping,
        key: &str,
        item_name: impl Fn(&Value) -> Option<&str>,
        mut on_delete: impl FnMut(&str),
    ) -> Result<()> {
        if self.prepend.is_empty() && self.append.is_empty() && self.delete.is_empty() {
            return Ok(());
        }

        let mut merged = self.prepend;
        if let Some(base) = yaml_merge::get_mut(source, key) {
            let base = base.as_sequence_mut().ok_or_else(|| anyhow!("{key} must be a list"))?;
            merged.extend(std::mem::take(base).into_iter().filter(|value| {
                if let Some(name) = item_name(value).filter(|&name| self.delete.contains(name)) {
                    on_delete(name);
                    false
                } else {
                    true
                }
            }));
            merged.extend(self.append);
            *base = merged;
        } else {
            merged.extend(self.append);
            if !merged.is_empty() {
                source.insert(Value::String(key.to_owned()), Value::Sequence(merged));
            }
        }
        Ok(())
    }
}

fn object_name(value: &Value) -> Option<&str> {
    yaml_merge::get(value.as_mapping()?, "name")?.as_str()
}

fn prune_proxy_references(source: &mut Mapping, removed: &mut HashSet<String>) {
    if removed.is_empty() {
        return;
    }
    if let Some(proxies) = yaml_merge::get(source, PROXIES).and_then(Value::as_sequence) {
        for name in proxies.iter().filter_map(object_name) {
            removed.remove(name);
        }
    }
    let is_removed = |proxy: &Value| proxy.as_str().is_some_and(|name| removed.contains(name));
    let references_removed_proxy = |group: &Value| {
        group
            .as_mapping()
            .and_then(|mapping| yaml_merge::get(mapping, PROXIES))
            .and_then(Value::as_sequence)
            .is_some_and(|proxies| proxies.iter().any(&is_removed))
    };
    if !removed.is_empty()
        && yaml_merge::get(source, PROXY_GROUPS)
            .and_then(Value::as_sequence)
            .is_some_and(|groups| groups.iter().any(&references_removed_proxy))
        && let Some(groups) =
            yaml_merge::get_mut(source, PROXY_GROUPS).and_then(Value::as_sequence_mut)
    {
        for group in groups {
            if references_removed_proxy(group)
                && let Some(proxies) = group
                    .as_mapping_mut()
                    .and_then(|mapping| yaml_merge::get_mut(mapping, PROXIES))
                    .and_then(Value::as_sequence_mut)
            {
                proxies.retain(|proxy| !is_removed(proxy));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compose_yaml(source: &str, overrides: &[&str]) -> Result<Mapping> {
        let source = yaml_serde::from_str(source)?;
        let overrides = overrides
            .iter()
            .map(|yaml| yaml_serde::from_str(yaml))
            .collect::<Result<Vec<OverrideMetadata>, _>>()?;
        compose_config(source, overrides)
    }

    #[test]
    fn fields_merge_in_binding_order_and_preserve_null() -> Result<()> {
        let merged = compose_yaml(
            r#"
allow-lan: true
mixed-port: 7890
dns: {enable: false, nameserver: [old, second], ipv6: true}
"#,
            &[
                r#"
name: First
overrides:
  allow-lan: false
  dns: {enable: true, nameserver: [first]}
"#,
                r#"
name: Second
overrides:
  mixed-port: null
  dns: {nameserver: [last]}
"#,
            ],
        )?;
        let expected: Mapping = yaml_serde::from_str(
            r#"
allow-lan: false
mixed-port: null
dns: {enable: true, nameserver: [last], ipv6: true}
"#,
        )?;
        assert_eq!(merged, expected);
        Ok(())
    }

    #[test]
    fn applies_field_merge_rules_to_inherited_values() -> Result<()> {
        let config = compose_yaml(
            r#"
defaults: &defaults
  dns: {enable: false, nameserver: [old], nameserver-policy: {old.example: old}}
  tun: {enable: false, mtu: 1500}
  hosts: {old.example: old}
  proxy-providers:
    first: {health-check: {enable: true, interval: 300}}
    second: {type: http}
  unrelated: {keep: true}
<<: *defaults
"#,
            &[r#"
name: New settings
settings: &settings
  dns: {enable: true, nameserver-policy: {new.example: new}}
  tun: {enable: true}
  hosts: {new.example: new}
  proxy-providers:
    first: {health-check: {interval: 600}}
overrides:
  <<: *settings
"#],
        )?;
        assert_eq!(config["dns"]["enable"].as_bool(), Some(true));
        assert_eq!(config["dns"]["nameserver"][0].as_str(), Some("old"));
        assert!(config["dns"]["nameserver-policy"].get("old.example").is_none());
        assert_eq!(config["tun"]["mtu"].as_u64(), Some(1500));
        assert_eq!(config["tun"]["enable"].as_bool(), Some(true));
        assert!(config["hosts"].get("old.example").is_none());
        assert_eq!(config["hosts"]["new.example"].as_str(), Some("new"));
        let providers = &config["proxy-providers"];
        assert_eq!(providers["first"]["health-check"]["enable"].as_bool(), Some(true));
        assert_eq!(providers["first"]["health-check"]["interval"].as_u64(), Some(600));
        assert_eq!(providers["second"]["type"].as_str(), Some("http"));
        assert!(config.contains_key("<<"));
        assert!(!config.contains_key("unrelated"));
        Ok(())
    }

    #[test]
    fn list_edits_resolve_inherited_names_and_keep_other_merge_keys() -> Result<()> {
        let config = compose_yaml(
            r#"
first: &first {name: removed, type: direct}
second: &second {name: kept, type: reject}
lists: &lists
  proxies:
    - <<: [*first, *second]
    - <<: *second
    - <<: *first
      name: null
  proxy-groups:
    - <<: {name: group, proxies: [removed, kept]}
<<: *lists
"#,
            &[r#"
name: Remove node
proxies: {delete: [removed]}
"#],
        )?;
        let proxies = config["proxies"].as_sequence().unwrap();
        assert_eq!(proxies.len(), 2);
        assert_eq!(object_name(&proxies[0]), Some("kept"));
        assert!(proxies[0].get("<<").is_some());
        assert!(proxies[1]["name"].is_null());
        let group = &config["proxy-groups"][0];
        assert!(group.get("<<").is_some());
        assert_eq!(group["proxies"].as_sequence().unwrap(), &[Value::from("kept")]);
        assert!(config.contains_key("<<"));
        Ok(())
    }

    #[test]
    fn allow_lan_widens_loopback_bind_addresses() -> Result<()> {
        let enable_lan = r#"
name: Enable LAN
overrides:
  allow-lan: true
"#;
        let without_address = compose_yaml("mixed-port: 7890", &[enable_lan])?;
        assert_eq!(without_address["allow-lan"].as_bool(), Some(true));
        assert!(!without_address.contains_key("bind-address"));

        for address in ["localhost", " LOCALHOST ", "127.0.0.2", "127.1", "127.0.1", "::1", "[::1]"]
        {
            let source = format!(r#"bind-address: "{address}""#);
            let config = compose_yaml(&source, &[enable_lan])?;
            assert_eq!(config["bind-address"].as_str(), Some("*"), "{address}");
        }

        let custom_address = r#"
name: Bind to a specific address
overrides:
  bind-address: 192.168.1.2
"#;
        let custom = compose_yaml("bind-address: localhost", &[enable_lan, custom_address])?;
        assert_eq!(custom["bind-address"].as_str(), Some("192.168.1.2"));

        let disabled = compose_yaml(
            r#"
allow-lan: false
bind-address: localhost
"#,
            &[],
        )?;
        assert_eq!(disabled["bind-address"].as_str(), Some("localhost"));
        Ok(())
    }

    #[test]
    fn list_changes_only_delete_from_the_source() -> Result<()> {
        let merged = compose_yaml(
            "rules: [delete-me, keep, delete-me]",
            &[
                r#"
name: First
rules: {prepend: [first], append: [delete-me, first-end], delete: [delete-me]}
"#,
                r#"
name: Second
rules: {prepend: [second], append: [second-end], delete: [first]}
"#,
            ],
        )?;
        let expected: Mapping =
            yaml_serde::from_str("rules: [first, second, keep, delete-me, first-end, second-end]")?;
        assert_eq!(merged, expected);
        Ok(())
    }

    #[test]
    fn deleting_a_proxy_prunes_references_except_for_same_name_replacements() -> Result<()> {
        let merged = compose_yaml(
            r#"
proxies: [{name: removed}, {name: replaced, type: old}, {name: kept}]
proxy-groups:
  - {name: removed-group, proxies: [removed]}
  - {name: select, proxies: [removed, replaced, kept, DIRECT]}
"#,
            &[
                r#"
name: Delete
proxies: {delete: [removed, replaced]}
proxy-groups: {delete: [removed-group]}
"#,
                r#"
name: Replace
proxies: {append: [{name: replaced, type: new}]}
proxy-groups: {append: [{name: extra, proxies: [replaced, removed]}]}
"#,
            ],
        )?;
        let expected: Mapping = yaml_serde::from_str(
            r#"
proxies: [{name: kept}, {name: replaced, type: new}]
proxy-groups:
  - {name: select, proxies: [replaced, kept, DIRECT]}
  - {name: extra, proxies: [replaced]}
"#,
        )?;
        assert_eq!(merged, expected);
        Ok(())
    }

    #[test]
    fn list_edits_create_missing_lists_only_when_adding_items() -> Result<()> {
        let merged = compose_yaml(
            "mixed-port: 7890",
            &[r#"
name: Lists
rules: {delete: [missing]}
proxies: {prepend: [{name: example}]}
"#],
        )?;
        assert!(!merged.contains_key("rules"));
        assert_eq!(merged["proxies"][0]["name"].as_str(), Some("example"));
        let error = compose_yaml(
            "rules: null",
            &[r#"
name: Invalid
rules: {append: [example]}
"#],
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "rules must be a list");
        Ok(())
    }
}
