use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::{io, ptr};

static SIGINT_HANDLER: Mutex<()> = Mutex::new(());
// A signal handler gets no context pointer and may run on any thread, so the flag it sets
// must be process-wide. The lock above guarantees that only one guard uses it at a time.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// Temporarily catches SIGINT in this process while a foreground child runs, so Ctrl+C
/// reaches the child without terminating this process. The guard records whether an
/// interrupt arrived.
pub struct SigintGuard {
    old: Option<MaybeUninit<libc::sigaction>>,
    _exclusive: MutexGuard<'static, ()>,
}

extern "C" fn note_interrupt(_: libc::c_int) {
    // A lock-free atomic store is async-signal-safe.
    INTERRUPTED.store(true, Ordering::SeqCst);
}

impl SigintGuard {
    pub fn install() -> io::Result<Self> {
        let exclusive = SIGINT_HANDLER.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => io::Error::new(
                io::ErrorKind::WouldBlock,
                "A temporary SIGINT handler is already active",
            ),
            TryLockError::Poisoned(_) => io::Error::other("The SIGINT handler lock was poisoned"),
        })?;

        // Forget an interrupt that arrived for an earlier guard.
        INTERRUPTED.store(false, Ordering::SeqCst);

        // SAFETY: all-zero initializes the unused sigaction fields.
        let mut new: libc::sigaction = unsafe { std::mem::zeroed() };
        // A caught signal handler resets on exec, so the child can still receive SIGINT.
        new.sa_sigaction = note_interrupt as *const () as libc::sighandler_t;
        // Some libc implementations only write the fields they need back.
        let mut old = MaybeUninit::zeroed();
        // SAFETY: the mask and sigaction arguments point to valid writable storage.
        // The handler only stores into an atomic and is signal-safe.
        if unsafe {
            libc::sigemptyset(&mut new.sa_mask) == -1
                || libc::sigaction(libc::SIGINT, &new, old.as_mut_ptr()) == -1
        } {
            return Err(io::Error::last_os_error());
        }

        Ok(Self { old: Some(old), _exclusive: exclusive })
    }

    /// Returns true if Ctrl+C was pressed while this guard was installed.
    pub fn interrupted(&self) -> bool {
        INTERRUPTED.load(Ordering::SeqCst)
    }

    #[cfg(any(all(core_manage, target_os = "linux"), test))]
    pub fn restore(mut self) -> io::Result<()> {
        self.restore_handler()
    }

    fn restore_handler(&mut self) -> io::Result<()> {
        let Some(old) = &self.old else { return Ok(()) };
        // SAFETY: libc can restore the disposition it saved for SIGINT. Pass it
        // back directly because the saved mask may contain unused, unwritten bytes.
        if unsafe { libc::sigaction(libc::SIGINT, old.as_ptr(), ptr::null_mut()) } == -1 {
            return Err(io::Error::last_os_error());
        }
        self.old = None;
        Ok(())
    }
}

impl Drop for SigintGuard {
    fn drop(&mut self) {
        if let Err(error) = self.restore_handler() {
            tracing::error!(%error, "Could not restore SIGINT handler");
        }
    }
}

// Serialize tests that install or inspect the process-wide SIGINT handler.
#[cfg(test)]
pub(crate) static SIGINT_TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    fn current_sigint_handler() -> io::Result<libc::sighandler_t> {
        let mut current = MaybeUninit::<libc::sigaction>::uninit();
        // SAFETY: a null new disposition queries the handler into valid writable storage.
        if unsafe { libc::sigaction(libc::SIGINT, ptr::null(), current.as_mut_ptr()) } == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the successful query wrote the handler field.
        Ok(unsafe { ptr::addr_of!((*current.as_ptr()).sa_sigaction).read() })
    }

    #[test]
    fn records_sigint_restores_the_previous_handler_and_rejects_an_overlapping_guard()
    -> io::Result<()> {
        let _lock = SIGINT_TEST_LOCK.lock().unwrap();
        let old = current_sigint_handler()?;
        let guard = SigintGuard::install()?;
        assert!(!guard.interrupted());
        assert_eq!(current_sigint_handler()?, note_interrupt as *const () as libc::sighandler_t);
        assert!(
            matches!(SigintGuard::install(), Err(error) if error.kind() == io::ErrorKind::WouldBlock)
        );

        // SAFETY: raise delivers SIGINT to the calling thread, which runs the handler above.
        assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
        assert!(guard.interrupted());

        drop(guard);
        assert_eq!(current_sigint_handler()?, old);

        let guard = SigintGuard::install()?;
        assert!(!guard.interrupted());
        guard.restore()?;
        assert_eq!(current_sigint_handler()?, old);
        Ok(())
    }
}
