use std::io::{self, Write};
use std::process::{Command, Output, Stdio};
use std::thread;

use anyhow::{Context, Result, anyhow, ensure};

pub trait CommandExt {
    fn preview(&self) -> Result<()>;

    fn checked_output(&mut self) -> Result<Output>;

    fn run_checked(&mut self) -> Result<()> {
        self.checked_output().map(|_| ())
    }

    /// Stream the contents over stdin and discard stdout to keep profiles private.
    fn run_with_input(&mut self, contents: &[u8]) -> Result<()>;
}

impl CommandExt for Command {
    fn preview(&self) -> Result<()> {
        writeln!(io::stderr(), "$ {self:?}").context("Display command")
    }

    fn checked_output(&mut self) -> Result<Output> {
        self.preview()?;
        let output = self.output().with_context(|| format!("Run {self:?}"))?;
        check_status(self, &output)?;
        Ok(output)
    }

    fn run_with_input(&mut self, contents: &[u8]) -> Result<()> {
        self.preview()?;
        let mut child = self
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("Run {self:?}"))?;
        let mut stdin = child.stdin.take().context("Open child stdin")?;
        // Drain stderr while writing large profiles. If sudo exits early, report its
        // diagnostic before the broken pipe and always reap the child.
        let (output, written) = thread::scope(|scope| {
            let writer = scope.spawn(move || stdin.write_all(contents));
            (child.wait_with_output(), writer.join())
        });
        let output = output.with_context(|| format!("Wait for {self:?}"))?;
        check_status(self, &output)?;
        written.map_err(|_| anyhow!("Failed to join stdin writer"))?.context("Write child stdin")
    }
}

fn check_status(command: &Command, output: &Output) -> Result<()> {
    ensure!(
        output.status.success(),
        "{command:?} failed ({}): {}",
        output.status,
        strip_ansi_escapes::strip_str(String::from_utf8_lossy(&output.stderr)).trim()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_output_retains_stdout_and_cleans_error_diagnostics() -> Result<()> {
        let output = Command::new("printf").arg("stage").checked_output()?;
        assert_eq!(output.stdout, b"stage");
        let error = Command::new("sh")
            .args(["-c", r"printf '\033[31mdenied\033[0m\n' >&2; exit 1"])
            .run_checked()
            .unwrap_err();
        let message = error.to_string();
        assert!(message.ends_with(": denied"), "{message}");
        Ok(())
    }

    #[test]
    fn early_exit_reports_the_child_error_without_including_input() {
        let contents = "private-data".repeat(65536);
        let error = Command::new("sh")
            .args(["-c", "echo refused >&2; exit 1"])
            .run_with_input(contents.as_bytes())
            .unwrap_err();
        let message = error.to_string();
        assert!(message.ends_with(": refused"), "{message}");
        assert!(!message.contains("private-data"));
    }
}
