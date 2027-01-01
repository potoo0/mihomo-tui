use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::task::JoinHandle;

pub struct SigintGuard {
    interrupted: Arc<AtomicBool>,
    listener: JoinHandle<()>,
}

impl SigintGuard {
    pub fn install() -> io::Result<Self> {
        let mut ctrl_c = tokio::signal::windows::ctrl_c()?;
        let interrupted = Arc::new(AtomicBool::new(false));
        let flag = interrupted.clone();
        let listener = tokio::spawn(async move {
            while ctrl_c.recv().await.is_some() {
                flag.store(true, Ordering::SeqCst);
            }
        });
        Ok(Self { interrupted, listener })
    }

    pub fn interrupted(&self) -> bool {
        self.interrupted.load(Ordering::SeqCst)
    }
}

impl Drop for SigintGuard {
    fn drop(&mut self) {
        self.listener.abort();
    }
}
