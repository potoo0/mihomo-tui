use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::process::Command;
use std::time::Duration;

use anyhow::Result;
use tokio::sync::mpsc;

use super::linux::{copy_geo_asset, run_validation, scratch_home};
use super::{ApplyEvent, ApplyProfile, ApplyStep, ApplyTarget};
use crate::config::{MihomoApiConfig, MihomoApiEndpoint};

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
fn the_scratch_home_links_only_the_first_match_for_each_geo_database() -> Result<()> {
    let data = tempfile::tempdir()?;
    let selected = ["Country.mmdb", "aSn.MMDB", "geoip.dat", "GeoSite.dat"];
    let skipped = ["geoip.metadb", "geoip.db", "geosite.dat", "cache.db"];
    for name in skipped.into_iter().chain(selected) {
        fs::write(data.path().join(name), name)?;
    }
    fs::create_dir(data.path().join("rules"))?;

    let home = scratch_home(data.path())?;
    assert_eq!(fs::read_dir(home.path())?.count(), selected.len());
    for name in selected {
        let source = fs::metadata(data.path().join(name))?;
        let linked = fs::metadata(home.path().join(name))?;
        assert_eq!((linked.dev(), linked.ino()), (source.dev(), source.ino()));
    }
    assert_eq!(fs::metadata(home.path())?.permissions().mode() & 0o777, 0o700);

    // Without a data directory the check downloads whatever the configuration needs.
    let empty = scratch_home(&data.path().join("missing"))?;
    assert_eq!(fs::read_dir(empty.path())?.count(), 0);
    Ok(())
}

#[test]
fn mmdb_aliases_follow_filename_order_and_skip_directories() -> Result<()> {
    let data = tempfile::tempdir()?;
    fs::create_dir(data.path().join("Country.mmdb"))?;
    fs::write(data.path().join("geoip.db"), "db")?;
    fs::write(data.path().join("geoip.metadb"), "metadb")?;
    let home = scratch_home(data.path())?;
    assert_eq!(fs::read_to_string(home.path().join("geoip.db"))?, "db");
    assert!(!home.path().join("geoip.metadb").exists());

    fs::remove_file(data.path().join("geoip.db"))?;
    let home = scratch_home(data.path())?;
    assert_eq!(fs::read_to_string(home.path().join("geoip.metadb"))?, "metadb");
    Ok(())
}

#[test]
fn a_relative_geo_symlink_is_copied_as_a_regular_file() -> Result<()> {
    let data = tempfile::tempdir()?;
    fs::write(data.path().join("database"), "geo")?;
    symlink("database", data.path().join("GeoSite.dat"))?;

    let home = scratch_home(data.path())?;
    let asset = home.path().join("GeoSite.dat");
    assert!(!asset.is_symlink());
    assert_eq!(fs::read_to_string(asset)?, "geo");
    Ok(())
}

#[test]
fn failed_geo_copy_leaves_no_partial_database() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("missing");
    let destination = dir.path().join("Country.mmdb");
    fs::write(&destination, "partial")?;
    copy_geo_asset(&source, &destination)?;
    assert!(!destination.try_exists()?);
    copy_geo_asset(&source, &destination)?;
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
