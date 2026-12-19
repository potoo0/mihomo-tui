use std::fs::File;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, ensure};

use super::install::{Target, check_before_publish, confirm};
use crate::mihomo::privilege::{
    CommandExt, Privilege, check_directory_path, check_existing_ancestor,
};
use crate::utils::signal::SigintGuard;

pub fn publish_as_root(
    source: File,
    target: &Path,
    existing: Option<Target>,
    guard: &SigintGuard,
) -> Result<()> {
    let parent = target.parent().context("Missing destination directory")?;
    check_existing_ancestor(parent)?;
    confirm(&format!("Administrator access required. Install {target:?} with sudo?"), guard)?;
    let privilege = Privilege::detect();
    privilege.authenticate(guard)?;
    if check_existing_ancestor(parent)? != parent {
        run_command(privilege.command("mkdir").args(["-p", "--"]).arg(parent))?;
        check_directory_path(parent)?;
    }
    let stage = privilege.create_staged_file(parent)?;
    let result = (|| -> Result<()> {
        run_command(
            privilege
                .command("install")
                .args(["-m", "0755", "-T", "--", "/dev/stdin"])
                .arg(&stage)
                .stdin(source),
        )?;
        check_before_publish(target, existing, guard)?;
        let action = if existing.is_some() { "mv" } else { "ln" };
        run_command(privilege.command(action).args(["-T", "--"]).arg(&stage).arg(target))
    })();
    // A successful rename consumed the stage. A hard link left both names in place.
    if result.is_ok() && existing.is_some() {
        return Ok(());
    }
    finish_install(result, &stage, privilege.remove_file(&stage))
}

fn finish_install(result: Result<()>, stage: &Path, cleanup: Result<()>) -> Result<()> {
    if let Err(error) = cleanup {
        if result.is_ok() {
            eprintln!("Warning: Mihomo was installed, but could not remove {stage:?}: {error:#}");
        } else {
            tracing::warn!(stage = %stage.display(), %error, "Could not remove the staged file");
        }
    }
    result
}

fn run_command(command: &mut Command) -> Result<()> {
    command.preview()?;
    let status = command.process_group(0).status()?;
    ensure!(status.success(), "{command:?} failed ({status})");
    Ok(())
}

#[cfg(test)]
mod tests {
    use anyhow::anyhow;

    use super::*;

    #[test]
    fn cleanup_failure_does_not_change_the_install_outcome() {
        let stage = Path::new("/stage");
        let error =
            finish_install(Err(anyhow!("install failed")), stage, Err(anyhow!("cleanup failed")))
                .unwrap_err();
        assert_eq!(error.to_string(), "install failed");
        assert!(finish_install(Ok(()), stage, Err(anyhow!("cleanup failed"))).is_ok());
    }
}
