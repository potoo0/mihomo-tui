//! Mirrors serve only release files. Fetch the version and SHA256 digest directly
//! from the GitHub API so a compromised mirror cannot supply both a modified file
//! and a matching digest.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::{StreamExt, stream};
use reqwest::Client;
use url::Url;

use crate::config::GithubMirror;

/// Each probe reads this much of the real asset so the choice reflects throughput rather than
/// connection setup; a response that ends earlier counts as failed. Release archives are
/// several MiB, so that only rejects a truncated or wrong download.
const SAMPLE_SIZE: usize = 256 * 1024;
const CONCURRENCY: usize = 3;

pub fn download_sources(origin: Url, mirrors: &[GithubMirror]) -> Vec<Url> {
    let mut sources = vec![origin];
    for mirror in mirrors {
        let candidate = mirror.download_url(&sources[0]);
        if !sources.contains(&candidate) {
            sources.push(candidate);
        }
    }
    sources
}

/// Race the actual assets. Dropping the stream cancels all outstanding probes.
pub async fn select_fastest(client: &Client, sources: &[Url]) -> Result<Url> {
    match sources {
        [] => bail!("No download sources"),
        [only] => return Ok(only.clone()),
        _ => {}
    }
    let mut probes = stream::iter(sources)
        .map(|url| async move {
            let result = tokio::time::timeout(Duration::from_secs(30), probe(client, url))
                .await
                .context("Speed test timed out")
                .and_then(|result| result);
            (url, result)
        })
        .buffer_unordered(CONCURRENCY);
    while let Some((url, result)) = probes.next().await {
        match result {
            Ok(()) => return Ok(url.clone()),
            Err(error) => {
                eprintln!("Probe failed for {}: {error:#}", url.origin().ascii_serialization())
            }
        }
    }
    bail!("No usable download source")
}

async fn probe(client: &Client, url: &Url) -> Result<()> {
    let mut response = client
        .get(url.clone())
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(reqwest::Error::without_url)?;
    let mut received = 0;
    while received < SAMPLE_SIZE {
        let chunk = response
            .chunk()
            .await
            .map_err(reqwest::Error::without_url)?
            .context("Incomplete speed test response")?;
        received += chunk.len();
    }
    Ok(())
}
