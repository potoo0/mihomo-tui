use std::collections::HashSet;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use const_format::concatcp;
use reqwest::header::USER_AGENT;
use serde::{Deserialize, Serialize};
use strum::{EnumDiscriminants, EnumIter, IntoStaticStr};
use url::Url;
use yaml_serde::Mapping;

use super::compose::compose_config;
use super::overrides::OverrideStorage;
use crate::utils::atomic_file::{self, AtomicFileTransaction};
use crate::utils::id::generate_id;
use crate::utils::validation::{EmptyString, NonEmptyStr};

pub const PROFILE_METADATA_FILE: &str = "metadata.yaml";
pub const PROFILE_SOURCE_FILE: &str = "source.yaml";
pub const PROFILE_IMPORT_PREFIX: &str = ".import-";

/// Subscription servers pick the response format from the User-Agent, so identify as the
/// Clash-family client that consumes the Profile.
const SUBSCRIPTION_USER_AGENT: &str =
    concatcp!("clash.meta/mihomo-tui/v", env!("CARGO_PKG_VERSION"));
/// Largest subscription document accepted from a server.
const MAX_SUBSCRIPTION_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone)]
pub struct ProfileStorage {
    root: PathBuf,
}

#[derive(Clone, Debug)]
pub struct ProfileEntry {
    pub id: String,
    pub directory: PathBuf,
    pub metadata: ProfileMetadata,
    pub has_snapshot: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ProfileMetadata {
    pub name: String,
    pub source: ProfileSource,
    #[serde(default)]
    pub overrides: Vec<String>,
}

impl ProfileMetadata {
    pub fn validated_name(&self) -> Result<NonEmptyStr<'_>, EmptyString> {
        NonEmptyStr::try_from(self.name.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, EnumDiscriminants)]
#[serde(tag = "type", rename_all = "lowercase")]
#[strum_discriminants(name(ProfileSourceKind), derive(Default, EnumIter, IntoStaticStr))]
pub enum ProfileSource {
    #[strum_discriminants(default)]
    #[strum_discriminants(strum(serialize = "profile.source.subscription_url"))]
    Url { url: String },
    #[strum_discriminants(strum(serialize = "profile.source.local_file"))]
    File { path: PathBuf },
}

#[derive(Default)]
pub struct ProfileScan {
    pub entries: Vec<ProfileEntry>,
    pub errors: Vec<anyhow::Error>,
}

pub struct SourceSnapshot(Vec<u8>);

impl TryFrom<Vec<u8>> for SourceSnapshot {
    type Error = anyhow::Error;

    fn try_from(bytes: Vec<u8>) -> Result<Self> {
        parse_source(&bytes)?;
        Ok(Self(bytes))
    }
}

impl SourceSnapshot {
    pub fn with_preview(bytes: Vec<u8>) -> Result<(Self, String)> {
        let mut content = parse_source(&bytes)?;
        for (key, value) in &mut content {
            redact(key, value);
        }
        let preview =
            yaml_serde::to_string(&content).context("Could not render the source preview")?;
        Ok((Self(bytes), preview))
    }
}

impl ProfileStorage {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn for_current_user() -> Self {
        Self::new(crate::config::get_project_dir().data_local_dir().to_path_buf())
    }

    pub fn override_storage(&self) -> OverrideStorage {
        OverrideStorage::new(self.root.clone())
    }

    pub fn scan(&self) -> Result<ProfileScan> {
        let directory = self.root.join("profiles");
        let mut scan = ProfileScan::default();
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(scan),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Could not read {}", directory.display()));
            }
        };

        for item in entries {
            let result =
                item.context("Could not read a profile directory entry").and_then(read_entry);
            match result {
                Ok(Some(profile)) => scan.entries.push(profile),
                Ok(None) => {}
                Err(error) => scan.errors.push(error),
            }
        }

        scan.entries.sort_by(|left, right| {
            left.metadata.name.cmp(&right.metadata.name).then_with(|| left.id.cmp(&right.id))
        });
        Ok(scan)
    }

    /// Whether `id` names a Profile that [`Self::scan`] would list: a directory whose metadata
    /// can be read.
    pub fn exists(&self, id: &str) -> bool {
        self.profile_directory(id)
            .is_ok_and(|directory| read_metadata(&directory.join(PROFILE_METADATA_FILE)).is_ok())
    }

    pub async fn refresh(&self, entry: &ProfileEntry) -> Result<()> {
        let directory = self.profile_directory(&entry.id)?;
        let snapshot = read_source_with(&entry.metadata.source, SourceSnapshot::try_from).await?;
        tokio::task::spawn_blocking(move || {
            atomic_file::write(directory.join(PROFILE_SOURCE_FILE), &snapshot.0)
        })
        .await?
    }

    /// Composes the Profile and its bound overrides. The Mihomo API endpoint is injected by
    /// the caller, so the store stays independent of the active `mihomo-api` configuration.
    pub fn compose_candidate(&self, id: &str) -> Result<Mapping> {
        let directory = self.profile_directory(id)?;
        let metadata = read_metadata(&directory.join(PROFILE_METADATA_FILE))?;
        let snapshot = directory.join(PROFILE_SOURCE_FILE);
        let bytes = fs::read(&snapshot)
            .with_context(|| format!("Could not read source snapshot {}", snapshot.display()))?;
        let source = parse_source(&bytes).context("Invalid source snapshot")?;
        let storage = self.override_storage();
        let overrides = metadata.overrides.iter().map(|id| {
            storage.load(id).with_context(|| format!("Could not load bound override {id}"))
        });
        let overrides = overrides.collect::<Result<Vec<_>>>()?;
        compose_config(source, overrides).context("Could not compose profile")
    }

    pub fn create(&self, metadata: &ProfileMetadata, snapshot: &SourceSnapshot) -> Result<String> {
        let data = serialize_metadata(metadata)?;
        let profiles = self.root.join("profiles");
        fs::create_dir_all(&profiles)
            .with_context(|| format!("Could not create {}", profiles.display()))?;
        let id = generate_id("profile")?;
        let destination = profiles.join(&id);
        ensure!(!destination.exists(), "The new profile ID is already in use. Try saving again");
        let staged = tempfile::Builder::new()
            .prefix(PROFILE_IMPORT_PREFIX)
            .tempdir_in(&profiles)
            .context("Could not stage the new profile")?;
        atomic_file::write(staged.path().join(PROFILE_METADATA_FILE), data.as_bytes())?;
        atomic_file::write(staged.path().join(PROFILE_SOURCE_FILE), &snapshot.0)?;
        fs::rename(staged.path(), &destination).context("Could not publish the new profile")?;
        Ok(id)
    }

    pub fn rename(&self, id: &str, name: String) -> Result<()> {
        let path = self.profile_directory(id)?.join(PROFILE_METADATA_FILE);
        let mut metadata = read_metadata(&path)?;
        metadata.name = name;
        atomic_file::write(&path, serialize_metadata(&metadata)?.as_bytes())
    }

    pub fn update_overrides(&self, id: &str, bindings: Vec<String>) -> Result<()> {
        let _guard = super::OVERRIDE_BINDINGS_LOCK
            .lock()
            .map_err(|_| anyhow::anyhow!("Could not lock override bindings"))?;
        let path = self.profile_directory(id)?.join(PROFILE_METADATA_FILE);
        let mut metadata = read_metadata(&path)?;
        let mut seen = HashSet::with_capacity(bindings.len());
        let storage = self.override_storage();
        for binding in &bindings {
            ensure!(seen.insert(binding), "Override {binding} is already bound");
            if !metadata.overrides.contains(binding) {
                storage
                    .load(binding)
                    .with_context(|| format!("Could not bind override {binding}"))?;
            }
        }
        metadata.overrides = bindings;
        atomic_file::write(&path, serialize_metadata(&metadata)?.as_bytes())
    }

    pub fn update(
        &self,
        id: &str,
        metadata: &ProfileMetadata,
        snapshot: &SourceSnapshot,
    ) -> Result<()> {
        let directory = self.profile_directory(id)?;
        let metadata_path = directory.join(PROFILE_METADATA_FILE);
        let source_path = directory.join(PROFILE_SOURCE_FILE);
        (|| -> Result<()> {
            let mut transaction = AtomicFileTransaction::new().with_backup_prefix(".bak-");
            transaction.write(&source_path, &snapshot.0)?;
            transaction.write(&metadata_path, serialize_metadata(metadata)?.as_bytes())?;
            transaction.commit()
        })()
        .context("Could not update profile")
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        let directory = self.profile_directory(id)?;
        atomic_file::delete(directory, PROFILE_IMPORT_PREFIX)
    }

    fn profile_directory(&self, id: &str) -> Result<PathBuf> {
        let mut parts = Path::new(id).components();
        ensure!(
            matches!(parts.next(), Some(std::path::Component::Normal(name)) if name == id)
                && parts.next().is_none()
                && !id.starts_with(PROFILE_IMPORT_PREFIX),
            "Invalid profile ID"
        );
        let directory = self.root.join("profiles").join(id);
        let file_type = fs::symlink_metadata(&directory)
            .with_context(|| format!("Could not access profile {id}"))?
            .file_type();
        ensure!(file_type.is_dir(), "Profile {id} is missing its directory");
        Ok(directory)
    }
}

fn read_entry(entry: fs::DirEntry) -> Result<Option<ProfileEntry>> {
    if entry.file_name().to_str().is_some_and(|name| name.starts_with(PROFILE_IMPORT_PREFIX)) {
        return Ok(None);
    }
    let directory = entry.path();
    if !entry
        .file_type()
        .with_context(|| format!("Could not inspect {}", directory.display()))?
        .is_dir()
    {
        return Ok(None);
    }
    let path = directory.join(PROFILE_METADATA_FILE);
    let metadata = read_metadata(&path)?;
    let id = entry
        .file_name()
        .into_string()
        .map_err(|_| anyhow::anyhow!("Invalid profile directory name: {}", directory.display()))?;
    let has_snapshot = directory.join(PROFILE_SOURCE_FILE).is_file();
    Ok(Some(ProfileEntry { id, directory, metadata, has_snapshot }))
}

fn read_metadata(path: &Path) -> Result<ProfileMetadata> {
    let file = File::open(path)
        .with_context(|| format!("Could not open profile metadata {}", path.display()))?;
    let metadata: ProfileMetadata = yaml_serde::from_reader(file)
        .map_err(|error| yaml_error("Invalid profile metadata", &error))
        .with_context(|| format!("Could not load {}", path.display()))?;
    metadata
        .validated_name()
        .with_context(|| format!("Profile name is empty in {}", path.display()))?;
    Ok(metadata)
}

fn serialize_metadata(metadata: &ProfileMetadata) -> Result<String> {
    let name = metadata.validated_name().context("Profile name is required")?;
    let mut metadata = metadata.clone();
    name.as_str().clone_into(&mut metadata.name);
    yaml_serde::to_string(&metadata).context("Could not serialize profile metadata")
}

pub async fn read_source_with<T: Send + 'static>(
    source: &ProfileSource,
    prepare: impl FnOnce(Vec<u8>) -> Result<T> + Send + 'static,
) -> Result<T> {
    match source {
        ProfileSource::Url { url } => {
            let bytes = download(url).await?;
            tokio::task::spawn_blocking(move || prepare(bytes)).await?
        }
        ProfileSource::File { path } => {
            ensure!(path.is_absolute(), "The source file path must be absolute");
            let path = path.clone();
            tokio::task::spawn_blocking(move || {
                let bytes = fs::read(&path)
                    .with_context(|| format!("Could not read source file {}", path.display()))?;
                prepare(bytes)
            })
            .await?
        }
    }
}

async fn download(source: &str) -> Result<Vec<u8>> {
    let url = Url::parse(source).context("Invalid subscription URL")?;
    ensure!(
        matches!(url.scheme(), "http" | "https"),
        "The subscription URL must use HTTP or HTTPS"
    );
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
        .context("Could not initialize the subscription client")?;
    // reqwest errors carry the request URL, which contains the subscription token.
    let bytes = async {
        let mut response = client
            .get(url)
            .header(USER_AGENT, SUBSCRIPTION_USER_AGENT)
            .send()
            .await
            .map_err(reqwest::Error::without_url)?
            .error_for_status()
            .map_err(reqwest::Error::without_url)?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(reqwest::Error::without_url)? {
            ensure!(
                bytes.len() + chunk.len() <= MAX_SUBSCRIPTION_BYTES,
                "The subscription response exceeds the {} MiB limit",
                MAX_SUBSCRIPTION_BYTES / (1024 * 1024)
            );
            bytes.extend_from_slice(&chunk);
        }
        Ok::<_, anyhow::Error>(bytes)
    }
    .await
    .context("Could not download the subscription")?;
    Ok(bytes)
}

fn parse_source(bytes: &[u8]) -> Result<yaml_serde::Mapping> {
    let mapping: yaml_serde::Mapping =
        yaml_serde::from_slice(bytes).map_err(|error| yaml_error("Invalid source YAML", &error))?;
    ensure!(!mapping.is_empty(), "The source configuration is empty");
    Ok(mapping)
}

fn redact(key: &yaml_serde::Value, value: &mut yaml_serde::Value) {
    use yaml_serde::Value;
    if key.as_str().is_some_and(|key| {
        matches!(
            key.to_ascii_lowercase().as_str(),
            "secret"
                | "password"
                | "uuid"
                | "token"
                | "access-token"
                | "api-key"
                | "auth"
                | "auth-str"
                | "authentication"
                | "authorization"
                | "private-key"
                | "obfs-password"
                | "pre-shared-key"
                | "psk"
                | "username"
                | "url"
                | "headers"
                | "header"
        )
    }) {
        *value = Value::String("********".into());
        return;
    }
    match value {
        Value::Mapping(entries) => {
            for (key, value) in entries {
                redact(key, value);
            }
        }
        Value::Sequence(entries) => {
            for value in entries {
                redact(&Value::Null, value);
            }
        }
        Value::Tagged(tagged) => redact(key, &mut tagged.value),
        Value::String(text) if text.contains("://") => {
            *text = "********".into();
        }
        _ => {}
    }
}

fn yaml_error(message: &str, error: &yaml_serde::Error) -> anyhow::Error {
    if let Some(location) = error.location() {
        return anyhow::anyhow!(
            "{message} at line {}, column {}",
            location.line(),
            location.column()
        );
    }
    anyhow::anyhow!("{message}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_names_are_trimmed() -> Result<()> {
        let data = tempfile::tempdir()?;
        let storage = ProfileStorage::new(data.path().to_path_buf());
        let snapshot = SourceSnapshot::try_from(b"mixed-port: 7890\n".to_vec())?;
        let id = storage.create(
            &ProfileMetadata {
                name: "  Example  ".into(),
                source: ProfileSource::File { path: data.path().join("source.yaml") },
                overrides: Vec::new(),
            },
            &snapshot,
        )?;
        assert_eq!(storage.scan()?.entries[0].metadata.name, "Example");

        storage.rename(&id, "  Renamed  ".into())?;
        assert_eq!(storage.scan()?.entries[0].metadata.name, "Renamed");

        assert!(storage.rename(&id, "   ".into()).is_err());
        assert_eq!(storage.scan()?.entries[0].metadata.name, "Renamed");
        Ok(())
    }

    #[test]
    fn exists_requires_a_readable_profile_directory() -> Result<()> {
        let data = tempfile::tempdir()?;
        let storage = ProfileStorage::new(data.path().to_path_buf());
        let id = storage.create(
            &ProfileMetadata {
                name: "Example".into(),
                source: ProfileSource::Url { url: "https://example.com/config".into() },
                overrides: Vec::new(),
            },
            &SourceSnapshot::try_from(b"mixed-port: 7890\n".to_vec())?,
        )?;
        assert!(storage.exists(&id));
        assert!(!storage.exists("profile-missing"));
        assert!(!storage.exists(".import-staged"));

        // Unreadable metadata leaves the Profile out of `scan`, so it does not exist either.
        let metadata = storage.profile_directory(&id)?.join(PROFILE_METADATA_FILE);
        fs::write(&metadata, "name: ''\nsource: {type: file, path: source.yaml}\n")?;
        assert!(!storage.exists(&id));
        assert_eq!(storage.scan()?.entries.len(), 0);
        Ok(())
    }

    #[test]
    fn candidate_requires_its_snapshot_and_every_bound_override() -> Result<()> {
        let data = tempfile::tempdir()?;
        let storage = ProfileStorage::new(data.path().to_path_buf());
        let snapshot = SourceSnapshot::try_from(b"mixed-port: 7890\n".to_vec())?;
        let id = storage.create(
            &ProfileMetadata {
                name: "Example".into(),
                source: ProfileSource::File { path: data.path().join("source.yaml") },
                overrides: vec!["override-missing".into()],
            },
            &snapshot,
        )?;
        let error = storage.compose_candidate(&id).unwrap_err();
        assert!(error.to_string().contains("Could not load bound override override-missing"));

        fs::remove_file(storage.profile_directory(&id)?.join(PROFILE_SOURCE_FILE))?;
        let error = storage.compose_candidate(&id).unwrap_err();
        assert!(error.to_string().contains("Could not read source snapshot"));
        Ok(())
    }

    #[test]
    fn binding_save_and_override_delete_cannot_both_succeed() -> Result<()> {
        use std::sync::Barrier;

        use crate::store::manage::overrides::OverrideMetadata;

        let directory = tempfile::tempdir()?;
        let profiles = ProfileStorage::new(directory.path().to_path_buf());
        let overrides = profiles.override_storage();
        let profile = profiles.create(
            &ProfileMetadata {
                name: "Example".into(),
                source: ProfileSource::Url { url: "https://example.com/config".into() },
                overrides: Vec::new(),
            },
            &SourceSnapshot::try_from(b"mixed-port: 7890\n".to_vec())?,
        )?;
        let override_id = overrides
            .create(&OverrideMetadata { name: "Example override".into(), ..Default::default() })?;
        let start = Barrier::new(2);
        let (saved, deleted) = std::thread::scope(|scope| {
            let save = scope.spawn(|| {
                start.wait();
                profiles.update_overrides(&profile, vec![override_id.clone()])
            });
            start.wait();
            let deleted = overrides.delete(&override_id);
            (save.join().unwrap(), deleted)
        });
        assert_ne!(saved.is_ok(), deleted.is_ok());
        let saved_bindings = profiles.scan()?.entries.remove(0).metadata.overrides;
        if saved.is_ok() {
            assert_eq!(saved_bindings, [override_id]);
        } else {
            assert!(saved_bindings.is_empty());
            assert!(profiles.update_overrides(&profile, vec![override_id]).is_err());
        }
        Ok(())
    }

    #[test]
    fn replace_source_restores_the_snapshot_if_metadata_cannot_be_published() {
        let data = tempfile::tempdir().unwrap();
        let storage = ProfileStorage::new(data.path().to_path_buf());
        let mut metadata = ProfileMetadata {
            name: "Example".into(),
            source: ProfileSource::File { path: data.path().join("original.yaml") },
            overrides: Vec::new(),
        };
        let original = b"mode: rule\n";
        let id = storage
            .create(&metadata, &SourceSnapshot::try_from(original.to_vec()).unwrap())
            .unwrap();
        let profile = data.path().join("profiles").join(&id);
        let metadata_path = profile.join(PROFILE_METADATA_FILE);
        fs::remove_file(&metadata_path).unwrap();
        fs::create_dir(&metadata_path).unwrap();

        let snapshot = SourceSnapshot::try_from(b"mode: direct\n".to_vec()).unwrap();
        metadata.source = ProfileSource::File { path: data.path().join("other.yaml") };
        assert!(storage.update(&id, &metadata, &snapshot).is_err());
        assert_eq!(fs::read(profile.join(PROFILE_SOURCE_FILE)).unwrap(), original);
        assert!(metadata_path.is_dir());
    }

    #[test]
    fn scan_keeps_valid_profiles_and_reports_bad_metadata() {
        let data = tempfile::tempdir().unwrap();
        let storage = ProfileStorage::new(data.path().to_path_buf());
        assert!(storage.scan().unwrap().entries.is_empty());

        let valid = data.path().join("profiles/example");
        let broken = data.path().join("profiles/broken");
        fs::create_dir_all(&valid).unwrap();
        fs::create_dir_all(&broken).unwrap();
        fs::write(
            valid.join(PROFILE_METADATA_FILE),
            "name: Example\nsource:\n  type: url\n  url: https://example.com/config\noverrides: [first, second]\n",
        )
        .unwrap();
        fs::write(broken.join(PROFILE_METADATA_FILE), "not-a-mapping").unwrap();

        let scan = storage.scan().unwrap();
        assert_eq!(scan.entries.len(), 1);
        assert_eq!(scan.entries[0].id, "example");
        assert_eq!(scan.entries[0].metadata.overrides, ["first", "second"]);
        assert!(!scan.entries[0].has_snapshot);
        assert_eq!(scan.errors.len(), 1);
    }

    #[tokio::test]
    async fn refresh_keeps_last_valid_snapshot_when_local_source_is_invalid() {
        let data = tempfile::tempdir().unwrap();
        let storage = ProfileStorage::new(data.path().to_path_buf());
        let directory = data.path().join("profiles/example");
        let input = data.path().join("original.yaml");
        fs::create_dir_all(&directory).unwrap();
        fs::write(&input, "# Keep the source bytes\nmode: rule\n").unwrap();
        let entry = ProfileEntry {
            id: "example".into(),
            directory: directory.clone(),
            metadata: ProfileMetadata {
                name: "Example".into(),
                source: ProfileSource::File { path: input.clone() },
                overrides: Vec::new(),
            },
            has_snapshot: false,
        };

        storage.refresh(&entry).await.unwrap();
        let saved = fs::read(directory.join(PROFILE_SOURCE_FILE)).unwrap();
        assert_eq!(saved, fs::read(&input).unwrap());

        fs::write(&input, "- not-a-config\n").unwrap();
        assert!(storage.refresh(&entry).await.is_err());
        assert_eq!(fs::read(directory.join(PROFILE_SOURCE_FILE)).unwrap(), saved);

        fs::remove_file(&input).unwrap();
        assert!(storage.refresh(&entry).await.is_err());
        assert_eq!(fs::read(directory.join(PROFILE_SOURCE_FILE)).unwrap(), saved);
    }

    #[tokio::test]
    async fn save_new_uses_the_snapshot_previewed_before_the_original_changed() {
        let data = tempfile::tempdir().unwrap();
        let storage = ProfileStorage::new(data.path().to_path_buf());
        let input = data.path().join("original.yaml");
        let original = "# Keep the source bytes\nmode: rule\nsecret: example-secret\n";
        fs::write(&input, original).unwrap();
        let metadata = ProfileMetadata {
            name: "Local profile".into(),
            source: ProfileSource::File { path: input.clone() },
            overrides: Vec::new(),
        };
        let (snapshot, preview) =
            read_source_with(&metadata.source, SourceSnapshot::with_preview).await.unwrap();
        assert!(preview.contains("mode: rule"));
        assert!(!preview.contains("example-secret"));
        assert!(storage.scan().unwrap().entries.is_empty());

        fs::write(&input, "mode: global\n").unwrap();
        let id = storage.create(&metadata, &snapshot).unwrap();
        let profiles = storage.scan().unwrap();
        assert_eq!(profiles.entries[0].id, id);
        assert!(matches!(&profiles.entries[0].metadata.source,
            ProfileSource::File { path } if path == &input));
        assert_eq!(
            fs::read_to_string(data.path().join("profiles").join(id).join(PROFILE_SOURCE_FILE))
                .unwrap(),
            original
        );
        assert_eq!(fs::read_to_string(input).unwrap(), "mode: global\n");
    }
}
