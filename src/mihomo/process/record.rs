use std::os::fd::OwnedFd;
use std::str::from_utf8;
use std::time::{Duration, Instant};
use std::{fs, io};

use anyhow::{Context, Result, bail, ensure};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};
use serde::{Deserialize, Serialize};

const STOP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessRecord {
    pub pid: u32,
    start_time: u64,
    boot_id: String,
}

impl ProcessRecord {
    /// Reads the identity of the process with `pid` (pid, start time and boot id), or returns
    /// `None` if it has exited or is a zombie. Errors if `/proc` cannot be read or is malformed.
    pub fn read(pid: u32) -> Result<Option<Self>> {
        let Some(start_time) = read_start_time(pid)? else { return Ok(None) };
        let mut boot_id = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
        if boot_id.ends_with('\n') {
            boot_id.pop();
        }
        Ok(Some(Self { pid, start_time, boot_id }))
    }

    /// Returns true only if the exact process recorded here (same pid, start time and boot id)
    /// is still alive and not a zombie.
    pub fn is_alive(&self) -> Result<bool> {
        Ok(Self::read(self.pid)?.as_ref() == Some(self))
    }

    /// Sends SIGTERM to the recorded process and waits up to five seconds for it to exit.
    /// Returns without signalling if the process is already gone; the signal goes through a
    /// pidfd, so a reused pid is never hit.
    pub fn stop(&self) -> Result<()> {
        if !self.is_alive()? {
            return Ok(());
        }
        let Some(process) = open_pidfd(self.pid)? else { return Ok(()) };
        if !self.is_alive()? {
            return Ok(());
        }

        match pidfd_send_signal(&process, Signal::TERM) {
            Ok(()) | Err(Errno::SRCH) => {}
            Err(error) => return Err(error).context("Send SIGTERM to managed Mihomo"),
        }
        ensure!(wait_for_exit(&process, STOP_TIMEOUT)?, "Mihomo did not exit within five seconds");
        Ok(())
    }
}

/// A missing or exited process has no live start time.
pub fn read_start_time(pid: u32) -> Result<Option<u64>> {
    let stat = match fs::read(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat,
        // ENOENT: no such pid. ESRCH: the process exited between opening and reading its
        // stat file. Both mean the process is gone.
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                || error.raw_os_error() == Some(libc::ESRCH) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error).context("Read Mihomo process identity"),
    };
    parse_start_time(&stat)
}

fn parse_start_time(stat: &[u8]) -> Result<Option<u64>> {
    // The comm field may contain spaces, parentheses or non-UTF-8 bytes.
    let end = stat.iter().rposition(|byte| *byte == b')').context("Malformed process stat")?;
    let mut fields = from_utf8(&stat[end + 1..])?.split_whitespace();
    match fields.next() {
        Some("Z" | "X") => return Ok(None),
        Some(_) => {}
        None => bail!("Missing Mihomo process state"),
    }
    // starttime is field 22; pid, comm and state have already been consumed.
    let start_time = fields.nth(18).context("Missing Mihomo process start time")?.parse()?;
    Ok(Some(start_time))
}

/// Opens a pidfd for `pid`, or returns `None` if the process no longer exists.
pub fn open_pidfd(pid: u32) -> Result<Option<OwnedFd>> {
    let pid = i32::try_from(pid)
        .ok()
        .and_then(Pid::from_raw)
        .filter(|pid| *pid != Pid::INIT)
        .context("Invalid Direct process PID")?;
    match pidfd_open(pid, PidfdFlags::empty()) {
        Ok(fd) => Ok(Some(fd)),
        Err(Errno::SRCH) => Ok(None),
        Err(error) => Err(error).context("Open Mihomo pidfd"),
    }
}

/// Wait on the same pidfd we signalled, even if the numeric PID is reused.
fn wait_for_exit(process: &OwnedFd, timeout: Duration) -> Result<bool> {
    let mut fds = [PollFd::new(process, PollFlags::IN)];
    let deadline = Instant::now() + timeout;
    loop {
        // Recompute after EINTR so interruptions never extend the timeout.
        let remaining = deadline.saturating_duration_since(Instant::now());
        match poll(&mut fds, Some(&Timespec::try_from(remaining)?)) {
            Ok(0) => return Ok(false),
            Ok(_) => {
                // The child may already have been reaped by the launcher's wait thread.
                let events = fds[0].revents();
                ensure!(
                    events.intersects(PollFlags::IN | PollFlags::HUP),
                    "Unexpected Mihomo pidfd events: {events:?}"
                );
                return Ok(true);
            }
            Err(Errno::INTR) if Instant::now() >= deadline => return Ok(false),
            Err(Errno::INTR) => continue,
            Err(error) => return Err(error).context("Wait for Mihomo to exit"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, id};
    use std::thread;

    use super::*;

    #[test]
    fn stat_uses_the_last_parenthesis_and_field_22() -> Result<()> {
        let stat =
            b"123 (my ) core (\xff)) S 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 123456 23";
        assert_eq!(parse_start_time(stat)?, Some(123456));
        assert_eq!(parse_start_time(b"123 (core) Z")?, None);
        assert_eq!(parse_start_time(b"123 (core) X")?, None);
        Ok(())
    }

    #[test]
    fn malformed_stat_is_not_a_missing_process() {
        for stat in [
            "123 (core",
            "123 (core)",
            "123 (core) S 4",
            "123 (core) S 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 invalid",
        ] {
            assert!(parse_start_time(stat.as_bytes()).is_err(), "{stat}");
        }
    }

    #[test]
    fn pidfd_rejects_invalid_and_reserved_pids() {
        for pid in [0, 1, u32::MAX] {
            assert!(open_pidfd(pid).is_err(), "pid {pid}");
        }
    }

    #[test]
    fn pidfd_times_out_for_a_live_process_and_reports_a_reaped_child() -> Result<()> {
        let current = open_pidfd(id())?.context("Open this test process")?;
        assert!(!wait_for_exit(&current, Duration::from_millis(10))?);
        let mut child = Command::new("sleep").arg("30").spawn()?;
        let process = open_pidfd(child.id())?.context("Open child pidfd")?;
        child.kill()?;
        child.wait()?;
        assert!(wait_for_exit(&process, Duration::ZERO)?);
        Ok(())
    }

    #[test]
    fn stop_does_not_signal_a_reused_pid() -> Result<()> {
        let mut child = Command::new("sleep").arg("30").spawn()?;
        let mut stale = ProcessRecord::read(child.id())?.context("Read child identity")?;
        stale.start_time += 1;
        stale.stop()?;
        assert!(child.try_wait()?.is_none());
        child.kill()?;
        child.wait()?;
        Ok(())
    }

    #[test]
    fn read_recognizes_only_the_exact_live_process() -> Result<()> {
        // Pids stay far below u32::MAX, so no process can own this one.
        assert!(ProcessRecord::read(u32::MAX)?.is_none());

        let record = ProcessRecord::read(id())?.context("Read this test process")?;
        assert_eq!(
            record.boot_id,
            fs::read_to_string("/proc/sys/kernel/random/boot_id")?.trim_end()
        );
        assert!(record.is_alive()?);
        let reused = ProcessRecord {
            pid: record.pid,
            start_time: record.start_time + 1,
            boot_id: record.boot_id.clone(),
        };
        assert!(!reused.is_alive()?, "a reused pid must not match the record");

        // A child that exited before being reaped is a zombie, which counts as gone.
        let mut child = Command::new("sh").arg("-c").arg("exit 0").spawn()?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while ProcessRecord::read(child.id())?.is_some() {
            ensure!(Instant::now() < deadline, "The child did not exit");
            thread::sleep(Duration::from_millis(10));
        }
        child.wait()?;
        Ok(())
    }

    #[test]
    fn stop_skips_exited_processes_and_terminates_recorded_ones() -> Result<()> {
        // The process behind a stale record is gone, so nothing is signalled.
        let mut exited = Command::new("sleep").arg("30").spawn()?;
        let stale = ProcessRecord::read(exited.id())?.context("Read the exiting child")?;
        exited.kill()?;
        exited.wait()?;
        stale.stop()?;

        // A live process is signalled through its pidfd, so a reused pid is never hit.
        let mut child = Command::new("sleep").arg("30").spawn()?;
        ProcessRecord::read(child.id())?.context("Read the live child")?.stop()?;
        assert_eq!(child.wait()?.signal(), Some(libc::SIGTERM));
        Ok(())
    }
}
