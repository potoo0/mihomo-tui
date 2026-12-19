use std::fs;
use std::process::Command;
use std::time::Duration;

use anyhow::Result;
use tokio::sync::mpsc;

use super::linux::run_validation;
use super::{ApplyEvent, ApplyProfile, ApplyStep, ApplyTarget};
use crate::config::MihomoApiEndpoint;
use crate::mihomo::MihomoApiConfig;

fn request() -> (ApplyProfile, mpsc::UnboundedReceiver<ApplyEvent>) {
    let (progress, events) = mpsc::unbounded_channel();
    let (actions, _) = mpsc::unbounded_channel();
    let request = ApplyProfile { yaml: "mode: rule\n".into(), progress, actions, approval: None };
    (request, events)
}

#[tokio::test]
async fn a_stopped_core_needs_only_the_write() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("config.yaml");
    let api = MihomoApiConfig {
        endpoint: MihomoApiEndpoint::UnixSocket(dir.path().join("absent.sock")),
        secret: None,
    };
    let (request, mut events) = request();
    request.write_and_reload(ApplyTarget::direct(path.clone(), false), &api).await?;
    assert_eq!(fs::read_to_string(path)?, "mode: rule\n");
    assert!(matches!(events.try_recv()?, ApplyEvent::Started(ApplyStep::Write)));
    assert!(events.try_recv().is_err());
    Ok(())
}

#[tokio::test]
async fn a_failed_api_check_keeps_the_written_configuration_and_reports_reload() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("config.yaml");
    let api = MihomoApiConfig {
        endpoint: MihomoApiEndpoint::UnixSocket(dir.path().join("absent.sock")),
        secret: None,
    };
    let (request, mut events) = request();
    let error =
        request.write_and_reload(ApplyTarget::service(path.clone(), true), &api).await.unwrap_err();
    assert_eq!(fs::read_to_string(path)?, "mode: rule\n");
    assert!(matches!(events.try_recv()?, ApplyEvent::Started(ApplyStep::Write)));
    assert!(matches!(events.try_recv()?, ApplyEvent::Started(ApplyStep::Reload)));
    assert!(error.to_string().contains("Restart the Core"));
    assert!(format!("{error:#}").contains("GET /version"));
    Ok(())
}

#[test]
fn validation_ignores_success_output_and_cleans_short_errors() -> Result<()> {
    let mut success = Command::new("sh");
    success.args(["-c", "echo ok"]);
    run_validation(success, Duration::from_secs(5))?;

    let mut failure = Command::new("sh");
    failure.args(["-c", r"printf '\033[31minvalid\033[0m' >&2; exit 1"]);
    let message = run_validation(failure, Duration::from_secs(5)).unwrap_err().to_string();
    assert!(message.ends_with(":\ninvalid"), "{message}");
    Ok(())
}

#[test]
fn validation_reports_only_the_last_64_kib_of_long_errors() {
    let mut command = Command::new("sh");
    command.args(["-c", "printf 'discard%65536s' end; exit 1"]);
    let error = run_validation(command, Duration::from_secs(5)).unwrap_err().to_string();
    let (_, tail) = error.split_once("[Output truncated to the last 64 KiB]\n").unwrap();
    assert_eq!(tail.len(), 64 * 1024);
    assert!(tail.ends_with("end"));
}

#[test]
fn validation_stops_a_timed_out_child() {
    let mut command = Command::new("sleep");
    command.arg("10");
    let error = run_validation(command, Duration::ZERO).unwrap_err();
    assert!(error.to_string().contains("was killed"), "{error}");
}
