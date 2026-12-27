use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use rustix::process::geteuid;
use tempfile::TempDir;

use super::launch::safe_paths;
use super::*;
use crate::config::MihomoApiEndpoint;
use crate::mihomo::MihomoPaths;
use crate::mihomo::process::ProcessRecord;

#[test]
fn safe_paths_appends_the_inherited_list() {
    let config = Path::new("/etc/mihomo/config.yaml");
    assert_eq!(safe_paths(config, None), "/etc/mihomo");
    assert_eq!(safe_paths(config, Some(OsStr::new(""))), "/etc/mihomo");
    assert_eq!(
        safe_paths(config, Some(OsStr::new("/opt/rules:/srv"))),
        "/etc/mihomo:/opt/rules:/srv"
    );
}

fn fixture(directory: &TempDir) -> Result<(Direct, State)> {
    let root = directory.path();
    let core_path = root.join("direct-test");
    // This ELF accepts the Core arguments and exits successfully. Force explicit trust.
    fs::copy("/bin/true", &core_path)?;
    fs::set_permissions(&core_path, fs::Permissions::from_mode(0o775))?;
    let data_dir = root.join("missing/data");
    let config_path = root.join("config.yaml");
    fs::write(&config_path, "mixed-port: 7890\n")?;
    let backend = Direct::new(
        DirectConfig {
            paths: MihomoPaths { core_path, data_dir, config_path },
            log_max_archives: 8,
        },
        MihomoApiConfig {
            endpoint: MihomoApiEndpoint::UnixSocket(root.join("api.sock")),
            secret: None,
        },
    );
    let state = State::open(DirectPaths::new(root.join("runtime"), root.join("state")))?;
    let Err(BackendError::ConfirmationRequired(identity)) = backend.prepare_launch(&state) else {
        panic!("An untrusted executable must require confirmation");
    };
    assert_eq!(identity.path, fs::canonicalize(&backend.config.paths.core_path)?);
    assert!(!backend.config.paths.data_dir.exists());
    Executable::open(&backend.config.paths.core_path)?
        .approve(&identity, &state.paths.trust)
        .unwrap();
    Ok((backend, state))
}

#[test]
fn an_approved_command_can_start_in_a_new_private_data_directory() -> Result<()> {
    let directory = TempDir::new()?;
    let (backend, state) = fixture(&directory)?;
    let prepared = backend.prepare_launch(&state).unwrap();
    let data_dir = &backend.config.paths.data_dir;
    assert_eq!(fs::metadata(data_dir)?.permissions().mode() & 0o777, 0o700);
    let mut command = backend.build_command(&prepared);
    assert_eq!(command.get_current_dir(), Some(data_dir.as_path()));
    assert!(command.status()?.success());
    Ok(())
}

#[test]
fn failed_restart_preflight_keeps_the_running_core_and_record() -> Result<()> {
    let directory = TempDir::new()?;
    let (backend, state) = fixture(&directory)?;
    let paths = &backend.config.paths;
    // A dangling link passes the missing-directory check but cannot be created.
    fs::create_dir(paths.data_dir.parent().unwrap())?;
    std::os::unix::fs::symlink("no-target", &paths.data_dir)?;
    let mut child = Command::new("sleep").arg("10").spawn()?;
    let process = ProcessRecord::read(child.id())?.unwrap();
    state.save_record(&RunningCore { process, config_path: paths.config_path.clone() })?;
    let result = backend.run_locked(&state, CoreAction::Restart);
    let alive = child.try_wait()?.is_none();
    if alive {
        child.kill()?;
    }
    child.wait()?;
    let Err(BackendError::Failed(error)) = result else { panic!("Restart should fail") };
    assert!(error.to_string().contains("Create Mihomo data directory"), "{error:#}");
    assert!(alive);
    assert_eq!(state.load_record()?.unwrap().process.pid, child.id());
    Ok(())
}

#[test]
fn preparing_an_existing_data_directory_preserves_its_permissions() -> Result<()> {
    let directory = TempDir::new()?;
    let (backend, _) = fixture(&directory)?;
    let data_dir = &backend.config.paths.data_dir;
    fs::create_dir_all(data_dir)?;
    fs::set_permissions(data_dir, fs::Permissions::from_mode(0o750))?;
    backend.prepare_data_dir()?;
    assert_eq!(fs::metadata(data_dir)?.permissions().mode() & 0o777, 0o750);

    // Root is not subject to the directory mode this case relies on.
    if !geteuid().is_root() {
        for mode in [0o500, 0o600] {
            fs::set_permissions(data_dir, fs::Permissions::from_mode(mode))?;
            let result = backend.prepare_data_dir();
            fs::set_permissions(data_dir, fs::Permissions::from_mode(0o700))?;
            let error = result.unwrap_err();
            assert!(error.to_string().contains("manage.mode: service"), "{error:#}");
        }
    }
    Ok(())
}

#[test]
fn safe_paths_uses_the_same_resolved_file_as_the_launch_command() -> Result<()> {
    let directory = TempDir::new()?;
    let (backend, state) = fixture(&directory)?;
    let config = &backend.config.paths.config_path;
    let target = directory.path().join("external/active.yaml");
    fs::create_dir(target.parent().unwrap())?;
    fs::rename(config, &target)?;
    std::os::unix::fs::symlink(&target, config)?;
    let prepared = backend.prepare_launch(&state).unwrap();
    let command = backend.build_command(&prepared);
    let resolved = fs::canonicalize(target)?;
    assert_eq!(command.get_args().last(), Some(resolved.as_os_str()));
    let safe = command
        .get_envs()
        .find(|(key, _)| *key == "SAFE_PATHS")
        .and_then(|(_, value)| value)
        .unwrap();
    assert_eq!(std::env::split_paths(safe).next().as_deref(), resolved.parent());
    Ok(())
}
