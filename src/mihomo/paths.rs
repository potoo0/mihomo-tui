use std::path::{Component, Path, PathBuf};
use std::{fmt, fs};

use anyhow::{Context, Result, ensure};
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
    /// The Mihomo data directory.
    pub data_dir: PathBuf,
    /// The Mihomo configuration file, written by the Profiles tab's Apply action.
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
        Ok(())
    }

    pub(super) fn check_files(&self) -> Result<()> {
        ensure!(
            self.core_path.is_file(),
            "Mihomo executable {:?} is missing; run `{} core download` first",
            self.core_path,
            env!("CARGO_PKG_NAME")
        );
        ensure!(self.data_dir.is_dir(), "Mihomo data directory {:?} does not exist", self.data_dir);
        ensure!(
            self.config_path.is_file(),
            "Mihomo configuration {:?} is not a file",
            self.config_path
        );
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn resolve_config_path(&self) -> Result<PathBuf> {
        fs::canonicalize(&self.config_path).context("Resolve Mihomo configuration")
    }

    /// Compare normalized paths, resolving symlinks only when the paths differ.
    pub fn compare(&self, other: &Self) -> PathMatches {
        PathMatches {
            core: same_path(&self.core_path, &other.core_path),
            data: same_path(&self.data_dir, &other.data_dir),
            config: same_path(&self.config_path, &other.config_path),
        }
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

    #[test]
    fn configuration_and_arguments_normalize_paths_before_files_exist() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let base = directory.path();
        let mut paths = MihomoPaths {
            core_path: "../bin/./mihomo".into(),
            data_dir: base.join("missing/../data"),
            config_path: "../data/../config.yaml".into(),
        };
        paths.resolve_relative_to(&base.join("tui"))?;
        assert_eq!(paths.core_path, base.join("bin/mihomo"));
        assert_eq!(paths.data_dir, base.join("data"));
        assert_eq!(paths.config_path, base.join("config.yaml"));

        let argv = [
            base.join("old/../bin/mihomo").display().to_string(),
            "-d".to_owned(),
            base.join("old/../data").display().to_string(),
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
            data_dir: "link".into(),
            config_path: "link/../config.yaml".into(),
        };
        paths.resolve_relative_to(base)?;
        assert_eq!(paths.config_path, base.join("config.yaml"));

        assert!(paths.resolve_config_path().is_err());

        let target = base.join("actual.yaml");
        fs::write(&target, "")?;
        std::os::unix::fs::symlink(&target, &paths.config_path)?;
        assert_eq!(paths.resolve_config_path()?, fs::canonicalize(target)?);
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
    fn all_three_paths_must_match() {
        let matches = PathMatches { core: true, data: true, config: true };
        assert!(matches.all_match());
        assert!(!PathMatches { core: false, ..matches }.all_match());
        assert!(!PathMatches { data: false, ..matches }.all_match());
        assert!(!PathMatches { config: false, ..matches }.all_match());
    }
}
