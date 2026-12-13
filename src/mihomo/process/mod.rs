mod executable;
mod record;

use std::fs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::Result;
pub use executable::Executable;
pub use record::{ProcessRecord, open_pidfd};

/// Returns the pid of a running Mihomo process this backend did not start, or `None`.
pub fn find_external(core: &Path) -> Result<Option<u32>> {
    // Only a hint. The PID may have been reused, or the caller may use a different core.
    static LAST_PID: AtomicU32 = AtomicU32::new(0);

    let target = fs::metadata(core).ok().map(|metadata| (metadata.dev(), metadata.ino()));
    let matches = |pid, path: &Path| {
        matches_process(path, target) && matches!(record::read_start_time(pid), Ok(Some(_)))
    };
    let cached = LAST_PID.load(Ordering::Relaxed);
    if cached != 0 && matches(cached, Path::new(&format!("/proc/{cached}"))) {
        return Ok(Some(cached));
    }

    for entry in fs::read_dir("/proc")?.filter_map(Result::ok) {
        let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        if matches(pid, &entry.path()) {
            LAST_PID.store(pid, Ordering::Relaxed);
            return Ok(Some(pid));
        }
    }
    LAST_PID.store(0, Ordering::Relaxed);
    Ok(None)
}

fn matches_process(path: &Path, target: Option<(u64, u64)>) -> bool {
    const NAME: &[u8] = b"mihomo\n";
    // Read one extra byte to distinguish an exact match from a longer name containing '\n'.
    let mut buffer = [0; NAME.len() + 1];
    fs::File::open(path.join("comm"))
        .and_then(|mut file| file.read(&mut buffer))
        .is_ok_and(|size| &buffer[..size] == NAME)
        || target.is_some_and(|target| {
            fs::metadata(path.join("exe"))
                .is_ok_and(|metadata| (metadata.dev(), metadata.ino()) == target)
        })
}

#[cfg(test)]
mod tests {
    use std::process::{Child, Command};
    use std::thread;
    use std::time::{Duration, Instant};

    use anyhow::Context;

    use super::*;

    /// Starts a stand-in for a long-running process. An executable that was written a moment
    /// ago can still be reported as busy, so keep trying until the kernel releases it.
    fn spawn(program: &Path) -> Result<Child> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match Command::new(program).arg("30").spawn() {
                Ok(child) => return Ok(child),
                Err(error)
                    if error.raw_os_error() == Some(libc::ETXTBSY) && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => return Err(error).context("Start the stand-in process"),
            }
        }
    }

    #[test]
    fn comm_must_match_the_whole_process_name() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let comm = dir.path().join("comm");
        fs::write(&comm, "mihomo\n")?;
        assert!(matches_process(dir.path(), None));
        for name in ["mihomo", "mihomo-core\n", "mihomo\nx\n"] {
            fs::write(&comm, name)?;
            assert!(!matches_process(dir.path(), None), "{name:?}");
        }
        Ok(())
    }

    #[test]
    fn find_external_matches_the_executable_or_the_process_name() -> Result<()> {
        // Another Mihomo on this machine would be found first, so leave this to the user.
        if find_external(Path::new("/nonexistent/mihomo"))?.is_some() {
            eprintln!("skipped: another Mihomo process is already running");
            return Ok(());
        }
        let directory = tempfile::tempdir()?;
        let sleep = std::env::var_os("PATH")
            .and_then(|path| {
                std::env::split_paths(&path)
                    .map(|directory| directory.join("sleep"))
                    .find(|path| path.is_file())
            })
            .context("Find sleep in PATH")?;
        let missing = directory.path().join("missing");
        assert_eq!(find_external(&missing)?, None);

        // The executable identity matches whatever the process is called.
        let copy = directory.path().join("fake-core");
        fs::copy(&sleep, &copy)?;
        let mut child = spawn(&copy)?;
        assert_eq!(find_external(&copy)?, Some(child.id()));
        // A cached PID must still match the requested executable.
        assert_eq!(find_external(&missing)?, None);
        assert_eq!(find_external(&copy)?, Some(child.id()));

        // Once the cached process exits, a new scan must find its replacement.
        let mut replacement = spawn(&copy)?;
        assert_eq!(find_external(&copy)?, Some(child.id()));
        child.kill()?;
        child.wait()?;
        assert_eq!(find_external(&copy)?, Some(replacement.id()));
        replacement.kill()?;
        replacement.wait()?;
        assert_eq!(find_external(&copy)?, None);

        // A process name match needs no access to the executable.
        let named = directory.path().join("mihomo");
        fs::copy(&sleep, &named)?;
        let mut child = spawn(&named)?;
        assert_eq!(find_external(&named)?, Some(child.id()));
        assert_eq!(find_external(Path::new("/nonexistent/mihomo"))?, Some(child.id()));
        child.kill()?;
        child.wait()?;
        Ok(())
    }
}
