use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use indicatif::{ProgressBar, ProgressStyle};
use reqwest::Client;
use self_update::Extract;
use sha2::{Digest as _, Sha256};
use tokio::time::sleep;
use url::Url;

use super::asset::Asset;
use super::install;
use crate::api::github::mirror::{download_sources, select_fastest};
use crate::config::Config;
use crate::mihomo::BackendError;
use crate::utils::sha256;
use crate::utils::signal::SigintGuard;

const MAX_DOWNLOAD_SIZE: u64 = 64 * 1024 * 1024;
const STALL_TIMEOUT: Duration = Duration::from_secs(15);

pub async fn run(
    config: &Config,
    version: Option<&str>,
    requested: Option<&str>,
    output: Option<PathBuf>,
) -> Result<()> {
    let target = resolve_target(config, output)?;
    eprintln!("Target: {target:?}");
    let guard = SigintGuard::install()?;
    let existing = install::confirm_target(&target, &guard)?;
    let dir = tempfile::Builder::new()
        .prefix(".mihomo-download-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let archive = tokio::select! {
        result = download_archive(config, version, requested, dir.path()) => result?,
        _ = wait_for_interrupt(&guard) => return Err(BackendError::Cancelled.into()),
    };

    eprintln!("SHA256 verified. Extracting Mihomo...");
    Extract::from_source(&archive).extract_into(dir.path())?;
    let binary = archive.with_extension("");
    let source = open_binary(&binary)?;
    install::publish(source, &target, existing, &guard)?;
    println!("Mihomo installed at {target:?}");
    println!("Restart any running core manually.");
    #[cfg(target_os = "linux")]
    println!("Direct mode may ask you to confirm the new executable.");
    Ok(())
}

fn resolve_target(config: &Config, output: Option<PathBuf>) -> Result<PathBuf> {
    let target = match output.as_deref() {
        Some(path) => path,
        None => {
            let manage =
                config.manage.as_ref().context("Configure manage or specify --output <PATH>")?;
            &manage.paths().core_path
        }
    };
    ensure!(target.file_name().is_some(), "Invalid destination {target:?}");
    Ok(std::env::current_dir()?.join(target))
}

async fn download_archive(
    config: &Config,
    version: Option<&str>,
    requested: Option<&str>,
    dir: &Path,
) -> Result<PathBuf> {
    let client = download_client()?;
    let asset = Asset::resolve(&client, &config.mihomo_repo, version, requested).await?;
    let archive = dir.join(&asset.name);
    let sources = download_sources(asset.url, &config.github_mirrors);
    fetch(&client, sources, &archive, &asset.digest).await?;
    Ok(archive)
}

async fn wait_for_interrupt(guard: &SigintGuard) {
    while !guard.interrupted() {
        sleep(Duration::from_millis(100)).await;
    }
}

#[cfg(target_os = "linux")]
fn open_binary(path: &Path) -> Result<File> {
    use crate::mihomo::process::Executable;

    fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    let executable = Executable::open(path)?;
    let mut file = executable.file().try_clone()?;
    std::io::Seek::rewind(&mut file)?;
    Ok(file)
}

#[cfg(not(target_os = "linux"))]
fn open_binary(path: &Path) -> Result<File> {
    use std::io::{Read, Seek};

    let mut file = File::open(path)?;
    let mut magic = [0; 4];
    file.read_exact(&mut magic)?;
    let valid = match std::env::consts::OS {
        "macos" => matches!(u32::from_be_bytes(magic), 0xcffaedfe | 0xcafebabe | 0xcafebabf),
        _ => &magic == b"\x7fELF",
    };
    ensure!(valid, "Invalid Mihomo executable for this platform");
    file.rewind()?;
    Ok(file)
}

fn download_client() -> Result<Client> {
    Ok(crate::api::configure_tls_roots(Client::builder())?
        .connect_timeout(Duration::from_secs(5))
        .read_timeout(STALL_TIMEOUT)
        .user_agent("mihomo-tui")
        .build()?)
}

/// Try each usable source until a download passes verification or none remain.
async fn fetch(client: &Client, mut sources: Vec<Url>, archive: &Path, digest: &str) -> Result<()> {
    while !sources.is_empty() {
        if sources.len() > 1 {
            eprintln!("Selecting download source...");
        }
        let url = select_fastest(client, &sources).await?;
        // Retry with a different source if the download or digest check fails.
        sources.retain(|source| source != &url);
        match download_verified(client, url, archive, digest, MAX_DOWNLOAD_SIZE).await {
            Ok(()) => return Ok(()),
            // File operations return io::Error directly. Network I/O stays inside reqwest::Error.
            Err(error) if sources.is_empty() || error.is::<std::io::Error>() => return Err(error),
            Err(error) => eprintln!("Download failed: {error:#}. Trying another source."),
        }
    }
    bail!("No download sources")
}

async fn download_verified(
    client: &Client,
    url: Url,
    path: &Path,
    digest: &str,
    max_size: u64,
) -> Result<()> {
    let origin = url.origin().ascii_serialization();
    eprintln!("Downloading from {origin}");
    let mut response = client
        .get(url)
        .timeout(Duration::from_secs(300))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(reqwest::Error::without_url)?;
    let size = response.content_length();
    ensure!(size.is_none_or(|len| len <= max_size), "Download exceeds {max_size} bytes");

    let progress = download_progress(size)?;
    let mut file = BufWriter::new(File::create(path)?);
    let mut hash = Sha256::new();
    let mut downloaded = 0;
    while let Some(chunk) = response.chunk().await.map_err(reqwest::Error::without_url)? {
        downloaded += chunk.len() as u64;
        ensure!(downloaded <= max_size, "Download exceeds {max_size} bytes");
        file.write_all(&chunk)?;
        hash.update(&chunk);
        progress.set_position(downloaded);
    }
    file.flush()?;
    ensure!(sha256::to_hex(&hash.finalize()) == digest, "SHA256 mismatch for {origin}");
    progress.finish_with_message("Done");
    Ok(())
}

fn download_progress(size: Option<u64>) -> Result<ProgressBar> {
    let Some(size) = size.filter(|&size| size > 0) else {
        return Ok(ProgressBar::hidden());
    };
    let style = ProgressStyle::with_template(
        "[{elapsed_precise}] [{bar:40}] {bytes}/{total_bytes} ({eta}) {msg}",
    )?
    .progress_chars("=>-");
    Ok(ProgressBar::new(size).with_style(style))
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;
    use tokio::time::timeout;

    use super::*;

    async fn serve(response: &[u8], requests: usize) -> Result<Url> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = Url::parse(&format!("http://{}/archive", listener.local_addr()?))?;
        let response = response.to_vec();
        tokio::spawn(async move {
            for _ in 0..requests {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(socket);
                let mut line = String::new();
                while stream.read_line(&mut line).await.unwrap() != 0 && line != "\r\n" {
                    line.clear();
                }
                // A probe or a failed local write can close the connection early.
                let _ = stream.write_all(&response).await;
            }
        });
        Ok(url)
    }

    #[tokio::test]
    async fn verifies_chunked_download_without_content_length() -> Result<()> {
        let url = serve(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n2\r\nbc\r\n0\r\n\r\n",
            1,
        )
        .await?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("archive");
        download_verified(&download_client()?, url, &path, &sha256::hex(b"abc"), 3).await?;
        assert_eq!(fs::read(path)?, b"abc");
        Ok(())
    }

    #[tokio::test]
    async fn rejects_oversized_downloads_with_or_without_content_length() -> Result<()> {
        let client = download_client()?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("archive");
        for response in [
            &b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n"[..],
            b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nabcd",
        ] {
            let url = serve(response, 1).await?;
            let error =
                download_verified(&client, url, &path, &sha256::hex(b"abcd"), 3).await.unwrap_err();
            assert!(error.to_string().contains("exceeds 3 bytes"));
            if path.exists() {
                assert!(fs::metadata(&path)?.len() <= 3);
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn reports_download_failures_without_exposing_signed_urls() -> Result<()> {
        let client = download_client()?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("archive");
        for (response, expected) in [
            (&b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n"[..], "403"),
            (b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nbad", "SHA256 mismatch"),
        ] {
            let mut url = serve(response, 1).await?;
            url.set_query(Some("token=secret"));
            let error = fetch(&client, vec![url], &path, &sha256::hex(b"abc")).await.unwrap_err();
            let message = format!("{error:#}");
            assert!(message.contains(expected), "{message}");
            assert!(!message.contains("secret"));
        }
        Ok(())
    }

    #[tokio::test]
    async fn preserves_local_file_errors_instead_of_retrying_a_failing_mirror() -> Result<()> {
        // Only this source can pass the probe. Serve it once more for the download.
        let mut response = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
        response.resize(response.len() + 256 * 1024, 0);
        let source = serve(&response, 2).await?;
        let fallback = serve(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n", 1).await?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("missing/asset.gz");
        let error =
            fetch(&download_client()?, vec![source, fallback], &path, "").await.unwrap_err();
        assert_eq!(error.downcast::<std::io::Error>()?.kind(), std::io::ErrorKind::NotFound);
        Ok(())
    }

    #[tokio::test]
    async fn retries_another_source_after_digest_mismatch() -> Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let origin = Url::parse(&format!("http://{}/", listener.local_addr()?))?;
        let mut good = origin.join("good")?;
        good.set_username("user").unwrap();
        good.set_password(Some("pass")).unwrap();
        let server = tokio::spawn(async move {
            let mut bad_requests = 0;
            while let Ok((socket, _)) = listener.accept().await {
                let mut stream = BufReader::new(socket);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                let bad = line.starts_with("GET /bad ");
                let mut authenticated = false;
                loop {
                    line.clear();
                    if stream.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    authenticated |= line.trim() == "authorization: Basic dXNlcjpwYXNz";
                }
                assert_eq!(authenticated, !bad);
                bad_requests += usize::from(bad);
                // Only the corrupt source provides enough data to win the probe.
                let body = if bad { vec![0; 256 * 1024] } else { b"abc".to_vec() };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes()).await;
                let _ = stream.write_all(&body).await;
                if !bad && bad_requests == 2 {
                    break;
                }
            }
            bad_requests
        });
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("archive");
        let sources = vec![good, origin.join("bad")?];
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        timeout(Duration::from_secs(5), fetch(&download_client()?, sources, &path, digest))
            .await??;
        assert_eq!(fs::read(path)?, b"abc");
        assert_eq!(timeout(Duration::from_secs(1), server).await??, 2);
        Ok(())
    }
}
