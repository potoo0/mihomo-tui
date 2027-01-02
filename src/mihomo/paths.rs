use std::path::{Component, Path, PathBuf};
use std::{fmt, fs, io};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

/// Paths of a Mihomo installation, shared by every management mode.
///
/// Configuration loading and command-line parsing resolve `.` and `..` lexically before
/// following symlinks. For example, `/opt/link/../config.yaml` means `/opt/config.yaml`.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct MihomoPaths {
    /// The Mihomo executable; `mihomo-tui core download` installs it here.
    pub core_path: PathBuf,
    /// Use a dedicated path containing a directory named `mihomo`, such as `/etc/mihomo`
    /// or `/var/lib/mihomo/my-data`. The username in `/home/<user>/` doesn't count.
    /// Direct creates this directory if missing. Uninstall can remove all its contents.
    pub data_dir: PathBuf,
    /// The Mihomo configuration file, written by the Profiles tab's Apply action.
    ///
    /// Keep it under `data_dir`. Mihomo reloads only files below its data directory or below
    /// one of `SAFE_PATHS`, so a Core this TUI starts runs with `SAFE_PATHS` set to this
    /// file's directory; a Core started any other way cannot reload a configuration outside
    /// its data directory.
    pub config_path: PathBuf,
}

/// Per-path comparison with the paths configured in the TUI.
#[derive(Clone, Copy, Debug)]
pub struct PathMatches {
    pub core: bool,
    pub data: bool,
    pub config: bool,
}

impl PathMatches {
    pub fn all_match(self) -> bool {
        self.core && self.data && self.config
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigRequirement {
    Required,
    AllowMissing,
}

#[cfg(target_os = "linux")]
impl ConfigRequirement {
    pub fn for_apply(running: bool) -> Self {
        if running { Self::Required } else { Self::AllowMissing }
    }
}

impl fmt::Display for MihomoPaths {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "core {:?}, data directory {:?}, configuration {:?}",
            self.core_path, self.data_dir, self.config_path
        )
    }
}

impl MihomoPaths {
    pub fn resolve_relative_to(&mut self, base: &Path) -> Result<()> {
        for (key, path) in [
            ("core-path", &mut self.core_path),
            ("data-dir", &mut self.data_dir),
            ("config-path", &mut self.config_path),
        ] {
            ensure!(!path.as_os_str().is_empty(), "`manage.{key}` cannot be empty");
            if path.is_relative() {
                *path = base.join(&*path);
            }
            ensure!(
                !path.to_string_lossy().chars().any(char::is_control),
                "`manage.{key}` cannot contain control characters, got {path:?}"
            );
            *path = normalize_path(path);
        }
        check_data_directory(&self.data_dir)
    }

    /// Checks what an operation needs before it touches Mihomo:
    ///
    /// - The executable must exist; `core download` installs it.
    /// - A data directory that exists must be a directory.
    /// - An existing configuration must be a regular file. Starting also requires it to exist
    ///   because Mihomo would otherwise create a default configuration. Apply can create it.
    pub(super) fn check_files(&self, config: ConfigRequirement) -> Result<()> {
        match metadata_of(&self.core_path)? {
            Some(metadata) => {
                ensure!(metadata.is_file(), "Mihomo executable {:?} is not a file", self.core_path);
            }
            None => bail!(
                "Mihomo executable {:?} is missing; run `{} core download` first",
                self.core_path,
                env!("CARGO_PKG_NAME")
            ),
        }
        if let Some(metadata) = metadata_of(&self.data_dir)? {
            ensure!(
                metadata.is_dir(),
                "Mihomo data directory {:?} is not a directory",
                self.data_dir
            );
        }
        match metadata_of(&self.config_path)? {
            Some(metadata) => {
                ensure!(
                    metadata.is_file(),
                    "Mihomo configuration {:?} is not a file",
                    self.config_path
                );
            }
            None if config == ConfigRequirement::Required => bail!(
                "Mihomo configuration {:?} does not exist; apply a Profile first",
                self.config_path
            ),
            None => {}
        }
        Ok(())
    }

    /// Resolve symlinks at the time of use. Apply may create a missing file when no Core
    /// is running, but a running Core must have an existing configuration.
    #[cfg(target_os = "linux")]
    pub(super) fn resolve_config_path(&self, config: ConfigRequirement) -> Result<PathBuf> {
        match fs::canonicalize(&self.config_path) {
            Err(error)
                if config == ConfigRequirement::AllowMissing
                    && error.kind() == io::ErrorKind::NotFound =>
            {
                Ok(self.config_path.clone())
            }
            result => result.context("Resolve Mihomo configuration"),
        }
    }

    /// Compare normalized paths, resolving symlinks only when the paths differ.
    pub fn compare(&self, other: &Self) -> PathMatches {
        PathMatches {
            core: same_path(&self.core_path, &other.core_path),
            data: same_path(&self.data_dir, &other.data_dir),
            config: same_path(&self.config_path, &other.config_path),
        }
    }

    /// Follow the configuration file itself when it is a symlink. Before the first
    /// Apply the file or even its parent directory may still be missing.
    pub fn config_directory(&self) -> PathBuf {
        if let Ok(mut resolved) = fs::canonicalize(&self.config_path) {
            resolved.pop();
            return resolved;
        }
        let parent = self
            .config_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("/"));
        fs::canonicalize(parent).unwrap_or_else(|_| parent.to_owned())
    }

    /// Whether the resolved directory is covered by Mihomo's data directory.
    pub fn data_dir_contains(&self, directory: &Path) -> bool {
        let data_dir = fs::canonicalize(&self.data_dir);
        directory.starts_with(data_dir.as_deref().unwrap_or(&self.data_dir))
    }
}

// Validate the normalized configuration path even when the directory doesn't exist yet.
fn check_data_directory(path: &Path) -> Result<()> {
    let dirs = directories::BaseDirs::new().context("Cannot determine home directory")?;
    let home = dirs.home_dir();
    // Ignore the username even when managing another user's installation.
    let relative = if let Ok(rest) = path.strip_prefix("/home") {
        let mut parts = rest.components();
        parts.next();
        parts.as_path()
    } else {
        path.strip_prefix(home).unwrap_or(path)
    };
    ensure!(
        relative.iter().any(|part| part == "mihomo"),
        "`manage.data-dir` must contain a directory named `mihomo`, got {path:?}"
    );

    let roots = [home, dirs.config_dir(), dirs.data_local_dir(), dirs.cache_dir()];
    ensure!(
        !roots.iter().any(|dir| dir.starts_with(path)),
        "`manage.data-dir` cannot be a user directory root or its ancestor, got {path:?}"
    );
    Ok(())
}

/// The metadata of `path`, or `None` when it does not exist. Any other error is returned, so
/// callers neither stat twice nor mistake a denied lookup for a missing path.
fn metadata_of(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("Inspect {path:?}")),
    }
}

/// Mihomo resolves relative `-d` and `-f` paths independently against the process's
/// working directory. With no config file override, it uses `config.yaml` in the
/// data directory.
///
/// The argument list alone does not tell us the process's working directory,
/// so this parser currently requires absolute paths.
impl TryFrom<&[String]> for MihomoPaths {
    type Error = &'static str;

    fn try_from(argv: &[String]) -> Result<Self, Self::Error> {
        let mut arguments = argv.iter().map(String::as_str);
        let core_path = Path::new(arguments.next().ok_or("Missing Mihomo executable")?);
        let mut data_dir = None;
        let mut config_path = None;
        while let Some(argument) = arguments.next() {
            let (flag, value) = match argument {
                "-d" | "--d" | "-f" | "--f" => {
                    (argument, arguments.next().ok_or("Missing Mihomo path argument")?)
                }
                _ => {
                    let Some(pair) = argument.split_once('=') else { continue };
                    pair
                }
            };
            match flag {
                "-d" | "--d" => data_dir = Some(Path::new(value)),
                "-f" | "--f" => config_path = Some(Path::new(value)),
                _ => {}
            }
        }
        let data_dir = data_dir.ok_or("Missing Mihomo data directory")?;
        if !core_path.is_absolute()
            || !data_dir.is_absolute()
            || config_path.is_some_and(Path::is_relative)
        {
            return Err("Mihomo paths must be absolute");
        }
        let data_dir = normalize_path(data_dir);
        let config_path = match config_path {
            Some(path) => normalize_path(path),
            None => data_dir.join("config.yaml"),
        };
        Ok(Self { core_path: normalize_path(core_path), data_dir, config_path })
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    left == right
        || matches!(
            (fs::canonicalize(left), fs::canonicalize(right)),
            (Ok(left), Ok(right)) if left == right
        )
}

// TODO: Switch to `Path::normalize_lexically` once stable. It returns an error for
// unresolved leading `..` components, which this implementation discards.
pub fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                normalized.pop();
            }
            Component::CurDir => {}
            component => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::ConfigRequirement::{AllowMissing, Required};
    use super::*;

    #[test]
    fn path_resolution_rejects_empty_input_and_control_characters() {
        for (base, core, data, config, key) in [
            ("base", "", "data", "config.yaml", "core-path"),
            ("base", "mihomo", "bad\tdata", "config.yaml", "data-dir"),
            ("base", "mihomo", "data", "bad\nconfig.yaml", "config-path"),
            ("bad\nbase", "mihomo", "data", "config.yaml", "core-path"),
        ] {
            let mut paths = MihomoPaths {
                core_path: core.into(),
                data_dir: data.into(),
                config_path: config.into(),
            };
            let error = paths.resolve_relative_to(Path::new(base)).unwrap_err();
            assert!(error.to_string().contains(key), "{error}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn data_directory_requires_a_dedicated_path() {
        for path in [
            "/",
            "/etc",
            "/var/lib",
            "/etc/my-mihomo/data",
            "/tmp/mihomo-tui",
            "/home/mihomo",
            "/home/mihomo/Documents",
            "/home/another/Mihomo",
        ] {
            assert!(check_data_directory(Path::new(path)).is_err(), "{path}");
        }
        let dirs = directories::BaseDirs::new().unwrap();
        for path in [dirs.home_dir(), dirs.config_dir(), dirs.cache_dir(), dirs.data_local_dir()] {
            assert!(check_data_directory(path).is_err(), "{path:?}");
        }
        for path in [
            "/etc/mihomo",
            "/var/lib/mihomo/my-data",
            "/opt/mihomo/instances/work/data",
            "/home/mihomo/.config/mihomo",
            "/home/another/mihomo/data",
            "/usr/share/mihomo",
        ] {
            assert!(check_data_directory(Path::new(path)).is_ok(), "{path}");
        }
    }

    #[test]
    fn configuration_and_arguments_normalize_paths_before_files_exist() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let base = directory.path();
        let mut paths = MihomoPaths {
            core_path: "../bin/./mihomo".into(),
            data_dir: base.join("missing/../mihomo/data"),
            config_path: "../data/../config.yaml".into(),
        };
        paths.resolve_relative_to(&base.join("tui"))?;
        assert_eq!(paths.core_path, base.join("bin/mihomo"));
        assert_eq!(paths.data_dir, base.join("mihomo/data"));
        assert_eq!(paths.config_path, base.join("config.yaml"));

        let argv = [
            base.join("old/../bin/mihomo").display().to_string(),
            "-d".to_owned(),
            base.join("old/../mihomo/data").display().to_string(),
            "-f".to_owned(),
            base.join("data/../config.yaml").display().to_string(),
        ];
        assert_eq!(MihomoPaths::try_from(argv.as_slice()).unwrap(), paths);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn config_path_resolves_parent_components_before_symlinks() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let base = directory.path();
        fs::create_dir_all(base.join("other/data"))?;
        std::os::unix::fs::symlink(base.join("other/data"), base.join("link"))?;
        let mut paths = MihomoPaths {
            core_path: "mihomo".into(),
            data_dir: "link/mihomo".into(),
            config_path: "link/../config.yaml".into(),
        };
        paths.resolve_relative_to(base)?;
        assert_eq!(paths.config_path, base.join("config.yaml"));
        assert_eq!(paths.resolve_config_path(AllowMissing)?, paths.config_path);
        assert!(paths.resolve_config_path(Required).is_err());

        let target = base.join("actual.yaml");
        fs::write(&target, "")?;
        std::os::unix::fs::symlink(&target, &paths.config_path)?;
        assert_eq!(paths.resolve_config_path(Required)?, fs::canonicalize(target)?);
        Ok(())
    }

    #[test]
    fn mihomo_paths_from_arguments() {
        let (core, data, config, default_config) = cfg_select! {
            windows => (
                r"C:\Program Files\Mihomo\mihomo.exe",
                r"C:\ProgramData\Mihomo",
                r"D:\My Profiles\custom.yaml",
                r"C:\ProgramData\Mihomo\config.yaml",
            ),
            _ => (
                "/usr/bin/mihomo",
                "/etc/mihomo",
                "/etc/my profiles/custom.yaml",
                "/etc/mihomo/config.yaml",
            ),
        };
        let data_arg = format!("-d={data}");
        let config_arg = format!("-f={config}");
        let cases: &[(&[&str], Option<[&str; 3]>)] = &[
            (&[core, "-d", data], Some([core, data, default_config])),
            (&[core, "-d", data, "-f", config], Some([core, data, config])),
            (&[core, &data_arg, &config_arg], Some([core, data, config])),
            (&[core, "--d", data, "--f", config], Some([core, data, config])),
            (&[], None),
            (&[core], None),
            (&[core, "-d"], None),
            (&[core, "-d", data, "-f"], None),
            (&["mihomo", "-d", data], None),
            (&[core, "-d", "mihomo"], None),
            (&[core, "-d", data, "-f", "config.yaml"], None),
            (&[core, "-d", r"C:relative"], None),
            (&[core, "-d", r"\without-drive"], None),
            (
                &[core, "-d", r"\\server\share\mihomo"],
                cfg!(windows).then_some([
                    core,
                    r"\\server\share\mihomo",
                    r"\\server\share\mihomo\config.yaml",
                ]),
            ),
            (
                &[core, "-d", "C:/mihomo", "-f", "C:/mihomo/custom.yaml"],
                cfg!(windows).then_some([core, "C:/mihomo", "C:/mihomo/custom.yaml"]),
            ),
        ];

        for &(args, expected) in cases {
            let argv: Vec<_> = args.iter().copied().map(String::from).collect();
            let expected = expected.map(|[core_path, data_dir, config_path]| MihomoPaths {
                core_path: core_path.into(),
                data_dir: data_dir.into(),
                config_path: config_path.into(),
            });
            assert_eq!(MihomoPaths::try_from(argv.as_slice()).ok(), expected, "argv: {args:?}");
        }
    }

    #[test]
    fn only_the_configuration_separates_starting_from_applying() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let paths = MihomoPaths {
            core_path: directory.path().join("mihomo"),
            // Kept outside the data directory so the two can be varied independently.
            config_path: directory.path().join("config.yaml"),
            data_dir: directory.path().join("data"),
        };

        // Nothing can validate the configuration without the executable.
        for check in [paths.check_files(Required), paths.check_files(AllowMissing)] {
            let error = check.unwrap_err().to_string();
            assert!(error.contains("core download"), "{error}");
        }
        fs::write(&paths.core_path, "\x7fELF")?;

        // The data directory may be created after these checks.
        let error = paths.check_files(Required).unwrap_err().to_string();
        assert!(error.contains("apply a Profile"), "{error}");
        paths.check_files(AllowMissing)?;
        fs::write(&paths.config_path, "mixed-port: 7890\n")?;
        paths.check_files(Required)?;
        paths.check_files(AllowMissing)?;

        fs::remove_file(&paths.config_path)?;
        fs::create_dir(&paths.config_path)?;
        for check in [paths.check_files(Required), paths.check_files(AllowMissing)] {
            assert!(
                check.unwrap_err().to_string().contains("is not a file"),
                "a directory is never a configuration"
            );
        }
        fs::remove_dir(&paths.config_path)?;
        fs::write(&paths.data_dir, "not a directory")?;
        for check in [paths.check_files(Required), paths.check_files(AllowMissing)] {
            assert!(
                check.unwrap_err().to_string().contains("is not a directory"),
                "a file is never a data directory"
            );
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn paths_match_through_canonicalization() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let real = directory.path().join("real");
        fs::create_dir(&real)?;
        let link = directory.path().join("link");
        std::os::unix::fs::symlink(&real, &link)?;
        assert!(same_path(&real, &link));
        let missing = directory.path().join("missing");
        assert!(same_path(&missing, &missing));
        assert!(!same_path(Path::new("/etc/mihomo/config.yaml"), Path::new("/etc/other.yaml")));
        Ok(())
    }

    #[test]
    fn config_directory_resolves_existing_parents_before_the_first_apply() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let paths = |config_path: PathBuf| MihomoPaths {
            core_path: PathBuf::from("/usr/bin/mihomo"),
            data_dir: directory.path().join("mihomo"),
            config_path,
        };

        let mut inside = paths(directory.path().join("data/../mihomo/config.yaml"));
        inside.resolve_relative_to(directory.path())?;
        assert_eq!(inside.config_directory(), directory.path().join("mihomo"));
        assert!(inside.data_dir_contains(&inside.config_directory()));

        fs::create_dir_all(directory.path().join("etc/mihomo"))?;
        let outside = paths(directory.path().join("etc/mihomo/config.yaml"));
        assert_eq!(
            outside.config_directory(),
            fs::canonicalize(directory.path().join("etc/mihomo"))?
        );
        assert!(!outside.data_dir_contains(&outside.config_directory()));

        assert_eq!(paths(PathBuf::from("/config.yaml")).config_directory(), fs::canonicalize("/")?);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn config_directory_follows_the_file_even_when_it_leaves_the_data_directory() -> Result<()> {
        let root = tempfile::tempdir()?;
        let data = root.path().join("data");
        let external = root.path().join("external");
        fs::create_dir(&data)?;
        fs::create_dir(&external)?;
        fs::write(external.join("active.yaml"), "")?;
        let paths = MihomoPaths {
            core_path: root.path().join("mihomo"),
            config_path: data.join("config.yaml"),
            data_dir: data,
        };
        std::os::unix::fs::symlink("../external/active.yaml", &paths.config_path)?;
        let directory = paths.config_directory();
        assert_eq!(directory, fs::canonicalize(external)?);
        assert!(!paths.data_dir_contains(&directory));
        Ok(())
    }

    #[test]
    fn all_three_paths_must_match() {
        let matches = PathMatches { core: true, data: true, config: true };
        assert!(matches.all_match());
        assert!(!PathMatches { core: false, ..matches }.all_match());
        assert!(!PathMatches { data: false, ..matches }.all_match());
        assert!(!PathMatches { config: false, ..matches }.all_match());
    }
}
