use std::fmt::Display;
use std::io::{self, ErrorKind, Read, Write};

pub fn confirm(prompt: impl Display) -> io::Result<bool> {
    confirm_interruptible(prompt, || false)
}

/// Check for cancellation between reads, including after a signal interrupts stdin.
pub fn confirm_interruptible(
    prompt: impl Display,
    interrupted: impl Fn() -> bool,
) -> io::Result<bool> {
    write!(io::stderr(), "{prompt} [y/N] ")?;
    io::stderr().flush()?;

    let mut answer = Vec::new();
    let mut stdin = io::stdin().lock();
    let mut byte = [0u8; 1];
    loop {
        if interrupted() {
            return Ok(false);
        }

        match stdin.read(&mut byte) {
            Ok(0) => break,
            Ok(_) if byte[0] == b'\n' => break,
            Ok(_) => answer.push(byte[0]),
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }

    Ok(!interrupted() && answer.trim_ascii().eq_ignore_ascii_case(b"y"))
}
