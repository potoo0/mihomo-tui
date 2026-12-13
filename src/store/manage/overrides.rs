use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use editable_fields_derive::EditableFields;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use yaml_serde::Mapping;

use super::profile::ProfileStorage;
use super::yaml_merge;
use crate::models::{FindProcessMode, LogLevel, TunnelMode};
use crate::utils::atomic_file;
use crate::utils::id::generate_id;
use crate::utils::validation::{EmptyString, NonEmptyStr, Port};

pub(super) const RULES: &str = "rules";
pub(super) const PROXIES: &str = "proxies";
pub(super) const PROXY_GROUPS: &str = "proxy-groups";
const LIST_KEYS: [&str; 3] = [RULES, PROXIES, PROXY_GROUPS];

#[derive(Clone)]
pub struct OverrideStorage {
    root: PathBuf,
}

#[derive(Default)]
pub struct OverrideScan {
    pub entries: Vec<OverrideEntry>,
    pub errors: Vec<anyhow::Error>,
}

#[derive(Clone, Debug)]
pub struct OverrideEntry {
    pub id: String,
    pub path: PathBuf,
    pub metadata: OverrideMetadata,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct OverrideMetadata {
    pub name: String,
    #[serde(default, skip_serializing_if = "OverrideConfig::is_empty")]
    pub overrides: OverrideConfig,
    #[serde(default, skip_serializing_if = "OverrideList::is_empty")]
    pub rules: OverrideList<String>,
    #[serde(default, skip_serializing_if = "OverrideList::is_empty")]
    pub proxies: OverrideList<Mapping>,
    #[serde(default, rename = "proxy-groups", skip_serializing_if = "OverrideList::is_empty")]
    pub proxy_groups: OverrideList<Mapping>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize, EditableFields)]
#[serde(default, rename_all = "kebab-case")]
pub struct OverrideConfig {
    #[editable]
    #[serde(skip_serializing_if = "OverrideValue::is_inherit")]
    pub allow_lan: OverrideValue<bool>,
    #[editable(text)]
    #[serde(skip_serializing_if = "OverrideValue::is_inherit")]
    pub mixed_port: OverrideValue<Port>,
    #[editable]
    #[serde(skip_serializing_if = "OverrideValue::is_inherit")]
    pub ipv6: OverrideValue<bool>,
    #[editable]
    #[serde(skip_serializing_if = "OverrideValue::is_inherit")]
    pub unified_delay: OverrideValue<bool>,
    #[editable]
    #[serde(skip_serializing_if = "OverrideValue::is_inherit")]
    pub log_level: OverrideValue<LogLevel>,
    #[editable]
    #[serde(skip_serializing_if = "OverrideValue::is_inherit")]
    pub mode: OverrideValue<TunnelMode>,
    #[editable]
    #[serde(skip_serializing_if = "OverrideValue::is_inherit")]
    pub find_process_mode: OverrideValue<FindProcessMode>,
    #[serde(default, flatten, deserialize_with = "deserialize_extra_fields")]
    extra: Mapping,
}

impl OverrideConfig {
    fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

fn deserialize_extra_fields<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Mapping, D::Error> {
    let fields = Mapping::deserialize(deserializer)?;
    if let Some(key) = LIST_KEYS.into_iter().find(|key| yaml_merge::get(&fields, key).is_some()) {
        return Err(D::Error::custom(format_args!(
            "overrides.{key} is not allowed; use the top-level {key} list with prepend, append, or delete"
        )));
    }
    Ok(fields)
}

/// An override key can be absent, explicitly null, or set to a concrete value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum OverrideValue<T> {
    #[default]
    Inherit,
    Null,
    Value(T),
}

impl<T> OverrideValue<T> {
    fn is_inherit(&self) -> bool {
        matches!(self, Self::Inherit)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for OverrideValue<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Option::<T>::deserialize(deserializer)?.map_or(Self::Null, Self::Value))
    }
}

impl<T: Serialize> Serialize for OverrideValue<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Inherit | Self::Null => serializer.serialize_none(),
            Self::Value(value) => value.serialize(serializer),
        }
    }
}

impl OverrideMetadata {
    pub fn validated_name(&self) -> Result<NonEmptyStr<'_>, EmptyString> {
        NonEmptyStr::try_from(self.name.as_str())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
pub struct OverrideList<T> {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prepend: Vec<T>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub append: Vec<T>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delete: Vec<String>,
}

impl<T> OverrideList<T> {
    fn is_empty(&self) -> bool {
        self.prepend.is_empty() && self.append.is_empty() && self.delete.is_empty()
    }
}

impl<T> Default for OverrideList<T> {
    fn default() -> Self {
        Self { prepend: Vec::new(), append: Vec::new(), delete: Vec::new() }
    }
}

impl OverrideStorage {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn for_current_user() -> Self {
        Self::new(crate::config::get_project_dir().data_local_dir().to_path_buf())
    }

    pub fn scan(&self) -> Result<OverrideScan> {
        let directory = self.root.join("overrides");
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(OverrideScan::default());
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Could not read {}", directory.display()));
            }
        };
        let mut scan = OverrideScan::default();
        for entry in entries {
            let result =
                entry.context("Could not read an override directory entry").and_then(read_entry);
            match result {
                Ok(Some(entry)) => scan.entries.push(entry),
                Ok(None) => {}
                Err(error) => scan.errors.push(error),
            }
        }
        scan.entries.sort_by(|left, right| {
            left.metadata.name.cmp(&right.metadata.name).then_with(|| left.id.cmp(&right.id))
        });
        Ok(scan)
    }

    pub fn load(&self, id: &str) -> Result<OverrideMetadata> {
        read_metadata(&override_path(&self.root, id)?)
    }

    pub fn load_yaml(&self, id: &str) -> Result<String> {
        let path = override_path(&self.root, id)?;
        fs::read_to_string(&path).with_context(|| format!("Could not read {}", path.display()))
    }

    pub fn create(&self, metadata: &OverrideMetadata) -> Result<String> {
        let content = serialize_metadata(metadata)?;
        let directory = self.root.join("overrides");
        fs::create_dir_all(&directory)
            .with_context(|| format!("Could not create {}", directory.display()))?;
        let id = generate_id("override")?;
        atomic_file::create(directory.join(format!("{id}.yaml")), content.as_bytes())?;
        Ok(id)
    }

    pub fn update(&self, id: &str, metadata: &OverrideMetadata) -> Result<()> {
        let content = serialize_metadata(metadata)?;
        let path = override_path(&self.root, id)?;
        atomic_file::write(path, content.as_bytes())
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        let _guard = super::OVERRIDE_BINDINGS_LOCK
            .lock()
            .map_err(|_| anyhow::anyhow!("Could not lock override bindings"))?;
        let path = override_path(&self.root, id)?;
        let profiles = ProfileStorage::new(self.root.clone()).scan()?;
        if let Some(error) = profiles.errors.first() {
            // An unreadable profile may still bind this override, so do not guess.
            bail!(
                "Cannot delete override {id} while {} profile(s) cannot be read. \
                 Fix or remove them first: {error:#}",
                profiles.errors.len()
            );
        }
        for profile in profiles.entries {
            ensure!(
                !profile.metadata.overrides.iter().any(|bound| bound == id),
                "Override is still bound to profile {}",
                profile.metadata.name
            );
        }
        fs::remove_file(&path).with_context(|| format!("Could not delete {}", path.display()))
    }
}

fn serialize_metadata(metadata: &OverrideMetadata) -> Result<String> {
    let name = metadata.validated_name().context("Override name is required")?;
    let mut metadata = metadata.clone();
    name.as_str().clone_into(&mut metadata.name);
    yaml_serde::to_string(&metadata).context("Could not serialize the override")
}

fn valid_id(id: &str) -> bool {
    id.starts_with("override-")
        && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn override_path(root: &Path, id: &str) -> Result<PathBuf> {
    ensure!(valid_id(id), "Invalid override ID");
    let path = root.join("overrides").join(format!("{id}.yaml"));
    ensure!(path.is_file(), "Override {id} is missing its YAML file");
    Ok(path)
}

fn read_entry(entry: fs::DirEntry) -> Result<Option<OverrideEntry>> {
    let filename = entry.file_name();
    let Some(id) =
        filename.to_str().and_then(|name| name.strip_suffix(".yaml")).filter(|id| valid_id(id))
    else {
        return Ok(None);
    };
    let path = entry.path();
    if !entry
        .file_type()
        .with_context(|| format!("Could not inspect {}", path.display()))?
        .is_file()
    {
        return Ok(None);
    }
    let metadata = read_metadata(&path)?;
    Ok(Some(OverrideEntry { id: id.to_owned(), path, metadata }))
}

fn read_metadata(path: &Path) -> Result<OverrideMetadata> {
    let file = File::open(path).with_context(|| format!("Could not open {}", path.display()))?;
    let metadata: OverrideMetadata = yaml_serde::from_reader(file)
        .with_context(|| format!("Could not load {}", path.display()))?;
    metadata
        .validated_name()
        .with_context(|| format!("Override name is empty in {}", path.display()))?;
    Ok(metadata)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_refuses_while_a_profile_cannot_be_read() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let profiles = ProfileStorage::new(directory.path().to_path_buf());
        let overrides = profiles.override_storage();
        let id =
            overrides.create(&OverrideMetadata { name: "Example".into(), ..Default::default() })?;
        let broken = directory.path().join("profiles").join("broken");
        fs::create_dir_all(&broken)?;
        // Unparseable metadata can still bind the override once it is repaired.
        fs::write(
            broken.join(crate::store::manage::profile::PROFILE_METADATA_FILE),
            format!("name: [\noverrides: [{id}]\n"),
        )?;

        let error = overrides.delete(&id).unwrap_err();
        assert!(error.to_string().contains("1 profile(s) cannot be read"));
        assert!(overrides.load(&id).is_ok());

        fs::remove_dir_all(&broken)?;
        overrides.delete(&id)?;
        assert!(overrides.load(&id).is_err());
        Ok(())
    }

    #[test]
    fn scan_loads_valid_overrides_alongside_invalid_files() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let storage = OverrideStorage::new(directory.path().to_path_buf());
        let id =
            storage.create(&OverrideMetadata { name: "Valid".into(), ..Default::default() })?;
        let invalid = directory.path().join("overrides/override-invalid.yaml");
        fs::write(&invalid, "name: [")?;

        let scan = storage.scan()?;
        assert_eq!(scan.entries.len(), 1);
        assert_eq!(scan.entries[0].id, id);
        assert_eq!(scan.errors.len(), 1);
        assert!(scan.errors[0].to_string().contains("override-invalid.yaml"));
        assert_eq!(storage.load(&id)?.name, "Valid");
        assert!(storage.load("override-invalid").is_err());
        Ok(())
    }

    #[test]
    fn empty_override_sections_are_omitted_on_save() -> Result<()> {
        let metadata = yaml_serde::from_str(
            "name: Example\noverrides: {}\nrules: {}\nproxies: {}\nproxy-groups: {}",
        )?;
        let output = serialize_metadata(&metadata)?;
        assert_eq!(output.trim(), "name: Example");
        let restored: OverrideMetadata = yaml_serde::from_str(&output)?;
        assert!(restored.overrides.is_empty());
        assert!(restored.rules.is_empty());
        assert!(restored.proxies.is_empty());
        assert!(restored.proxy_groups.is_empty());
        Ok(())
    }

    #[test]
    fn a_single_override_keeps_its_section() -> Result<()> {
        for section in [
            "overrides: {mixed-port: null}",
            "overrides: {allow-lan: false}",
            "overrides: {dns: {enable: true}}",
            "rules: {prepend: ['MATCH,DIRECT']}",
            "proxies: {append: [{name: Example, type: direct}]}",
            "proxy-groups: {delete: [Old]}",
        ] {
            let input = format!("name: Example\n{section}");
            let metadata: OverrideMetadata = yaml_serde::from_str(&input)?;
            assert_eq!(
                yaml_serde::to_value(metadata)?,
                yaml_serde::from_str::<yaml_serde::Value>(&input)?
            );
        }
        Ok(())
    }

    #[test]
    fn typed_overrides_round_trip_values_nulls_and_extra_yaml_keys() -> Result<()> {
        let input = "name: Example
overrides:
  allow-lan: false
  mixed-port: 65535
  unified-delay: null
  log-level: silent
  mode: global
  find-process-mode: off
  bind-address: '*'
  dns:
    nameserver: [1.1.1.1]";
        let metadata: OverrideMetadata = yaml_serde::from_str(input)?;
        let overrides = &metadata.overrides;
        assert_eq!(overrides.allow_lan, OverrideValue::Value(false));
        assert_eq!(overrides.mixed_port, OverrideValue::Value("65535".parse()?));
        assert_eq!(overrides.ipv6, OverrideValue::Inherit);
        assert_eq!(overrides.unified_delay, OverrideValue::Null);
        assert_eq!(overrides.log_level, OverrideValue::Value(LogLevel::Silent));
        assert_eq!(overrides.mode, OverrideValue::Value(TunnelMode::Global));
        assert_eq!(overrides.find_process_mode, OverrideValue::Value(FindProcessMode::Off));

        let output = yaml_serde::to_string(&metadata)?;
        let original: yaml_serde::Value = yaml_serde::from_str(input)?;
        let encoded: yaml_serde::Value = yaml_serde::from_str(&output)?;
        assert_eq!(encoded["overrides"], original["overrides"]);
        Ok(())
    }

    #[test]
    fn known_overrides_reject_invalid_yaml_values() {
        for invalid in [
            "allow-lan: 'true'",
            "ipv6: 1",
            "unified-delay: unknown",
            "mixed-port: '7890'",
            "mixed-port: 0",
            "mixed-port: 65536",
            "log-level: unknown",
            "mode: rules",
            "find-process-mode: auto",
        ] {
            let yaml = format!("name: Example\noverrides: {{ {invalid} }}");
            assert!(yaml_serde::from_str::<OverrideMetadata>(&yaml).is_err(), "{invalid}");
        }
    }

    #[test]
    fn list_keys_are_reserved_for_top_level_operations() -> Result<()> {
        for key in ["rules", "proxies", "proxy-groups"] {
            let yaml = format!("name: Example\noverrides: {{{key}: null}}");
            let error = yaml_serde::from_str::<OverrideMetadata>(&yaml).unwrap_err();
            assert!(error.to_string().contains(&format!("use the top-level {key} list")));
        }

        let inherited = r#"
name: Example
defaults: &defaults {proxies: []}
overrides:
  <<: [{<<: *defaults}]
"#;
        let error = yaml_serde::from_str::<OverrideMetadata>(inherited).unwrap_err();
        assert!(error.to_string().contains("overrides.proxies"));

        let nested = yaml_serde::from_str::<OverrideMetadata>(
            "name: Example\noverrides: {custom: {rules: [], proxies: []}}",
        )?;
        assert!(nested.overrides.extra.contains_key("custom"));
        Ok(())
    }

    #[test]
    fn override_lists_round_trip_typed_entries() -> Result<()> {
        let metadata: OverrideMetadata = yaml_serde::from_str(
            "name: Example
rules:
  prepend: ['DOMAIN,example.org,DIRECT']
  delete: ['MATCH,DIRECT']
proxies:
  append: [{name: New, type: direct}]
  delete: [Current, 10, true, null]
proxy-groups:
  prepend: [{name: Select, type: select, proxies: [DIRECT]}]
  delete: [Old Group]",
        )?;

        assert_eq!(metadata.rules.prepend, ["DOMAIN,example.org,DIRECT"]);
        assert_eq!(metadata.rules.delete, ["MATCH,DIRECT"]);
        assert_eq!(metadata.proxies.append[0]["name"].as_str(), Some("New"));
        assert_eq!(metadata.proxy_groups.prepend[0]["name"].as_str(), Some("Select"));

        let encoded = yaml_serde::to_value(&metadata)?;
        let proxy_deletions = ["Current", "10", "true", "null"];
        assert_eq!(encoded["proxies"]["delete"], yaml_serde::to_value(proxy_deletions)?);
        assert_eq!(encoded["proxy-groups"]["delete"], yaml_serde::to_value(["Old Group"])?);

        let reloaded: OverrideMetadata = yaml_serde::from_value(encoded)?;
        assert_eq!(reloaded.proxies.delete, proxy_deletions);
        assert_eq!(reloaded.proxy_groups.delete, ["Old Group"]);
        Ok(())
    }
}
