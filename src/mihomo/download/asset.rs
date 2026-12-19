use std::env::consts::{ARCH, OS};
use std::io::{self, IsTerminal};

use anyhow::{Context, Result, ensure};
use reqwest::Client;
use self_update::backends::github::Update;
use self_update::{Release, ReleaseAsset};
use url::Url;

use crate::mihomo::BackendError;
use crate::utils::selection::select;
use crate::version_update::github_owner_repo;

pub struct Asset {
    pub name: String,
    pub url: Url,
    pub digest: String,
}

impl Asset {
    pub async fn resolve(
        client: &Client,
        repository: &str,
        version: Option<&str>,
        requested: Option<&str>,
    ) -> Result<Self> {
        let (owner, repo) = github_owner_repo(repository).context("Invalid mihomo-repo")?;
        ensure!(safe_name(owner) && safe_name(repo), "Invalid mihomo-repo");
        ensure!(version.is_none_or(safe_name), "Invalid release tag");
        let github = Update::configure()
            .reqwest_async_client(client.clone())
            .repo_owner(owner)
            .repo_name(repo)
            .bin_name("mihomo")
            .current_version("0.0.0")
            .build_async()?;
        let release = match version {
            Some(tag) => github.get_release_version_async(tag).await?,
            None => github
                .get_latest_release_async()
                .await?
                .into_vec()
                .into_iter()
                .next()
                .context("No stable Mihomo release")?,
        };
        // self_update normalizes version strings and exposes API asset URLs. Mirrors
        // need the original tag and the public browser download URL.
        let tag = release
            .release_notes_url()
            .and_then(|url| url.split_once("/releases/tag/"))
            .map(|(_, tag)| tag)
            .context("Missing GitHub release tag")?;
        ensure!(safe_name(tag), "Unsupported GitHub release tag {tag:?}");
        eprintln!("Repository: {owner}/{repo}\nRelease: {tag}\nPlatform: {OS}/{ARCH}");
        let asset = choose(&release, requested)?;
        let digest = asset
            .digest()
            .and_then(|value| value.strip_prefix("sha256:"))
            .filter(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .context("GitHub did not provide a SHA256 digest for this asset")?;
        let mut url = Url::parse("https://github.com")?;
        url.path_segments_mut().unwrap().extend([
            owner,
            repo,
            "releases",
            "download",
            tag,
            asset.name(),
        ]);
        Ok(Self { name: asset.name().to_owned(), url, digest: digest.to_ascii_lowercase() })
    }
}

fn safe_name(value: &str) -> bool {
    !value.is_empty()
        && !matches!(value, "." | "..")
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

fn matches_platform(name: &str, os: &str, arch: &str) -> bool {
    let platform = if os == "macos" { "darwin" } else { os };
    let Some((target, name)) = name.strip_prefix("mihomo-").and_then(|s| s.split_once('-')) else {
        return false;
    };
    if target != platform {
        return false;
    }
    let cpu = name.split('-').next().unwrap_or_default();
    match arch {
        "x86_64" => cpu == "amd64",
        "x86" => cpu == "386",
        "aarch64" => cpu == "arm64",
        "arm" => cpu == "arm" || cpu.starts_with("armv"),
        "loongarch64" => cpu == "loong64",
        other => cpu == other,
    }
}

fn supported_archive(name: &str) -> bool {
    name.strip_suffix(".gz").is_some_and(safe_name) && !name.ends_with(".tar.gz")
}

fn choose<'a>(release: &'a Release, requested: Option<&str>) -> Result<&'a ReleaseAsset> {
    let mut assets = release.assets().iter().filter(|asset| supported_archive(asset.name()));
    if let Some(name) = requested {
        return assets
            .find(|asset| asset.name() == name)
            .with_context(|| format!("No supported archive named {name:?} for {OS}"));
    }
    let assets: Vec<_> = assets.filter(|asset| matches_platform(asset.name(), OS, ARCH)).collect();
    ensure!(!assets.is_empty(), "No matching asset for {OS}/{ARCH}. Specify --asset <NAME>");
    if let [only] = assets.as_slice() {
        return Ok(*only);
    }
    let names: Vec<_> = assets.iter().map(|asset| asset.name()).collect();
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        for name in names {
            eprintln!("  {name}");
        }
        anyhow::bail!("Selection requires a terminal. Specify --asset <NAME>");
    }
    let index = select("Select a release asset", &names)?.ok_or(BackendError::Cancelled)?;
    Ok(assets[index])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unmatched_build_requires_explicit_selection() -> Result<()> {
        let name = "custom-build.gz";
        let release = Release::builder()
            .version("1.0.0")
            .asset(ReleaseAsset::new(name, "https://example.com/custom-build.gz"))
            .build()?;
        assert!(choose(&release, None).unwrap_err().to_string().contains("--asset"));
        assert_eq!(choose(&release, Some(name))?.name(), name);
        Ok(())
    }

    #[test]
    fn architecture_filter_keeps_cpu_variants() {
        for (arch, name, matches) in [
            ("x86_64", "mihomo-linux-amd64-compatible-v1.gz", true),
            ("x86_64", "mihomo-linux-amd64-v3-v1.gz", true),
            ("x86_64", "mihomo-windows-amd64-v1.gz", false),
            ("arm", "mihomo-linux-arm64-v1.gz", false),
            ("arm", "mihomo-linux-armv7-v1.gz", true),
            ("aarch64", "mihomo-linux-arm64-v1.gz", true),
        ] {
            assert_eq!(matches_platform(name, "linux", arch), matches, "{arch} {name}");
        }
    }

    #[test]
    fn selects_native_release_formats() {
        for (os, arch, name) in [
            ("macos", "aarch64", "mihomo-darwin-arm64-v1.gz"),
            ("android", "aarch64", "mihomo-android-arm64-v8-v1.gz"),
        ] {
            assert!(supported_archive(name));
            assert!(matches_platform(name, os, arch));
            assert!(!matches_platform(name, "linux", arch));
        }
        assert!(!supported_archive("../mihomo.gz"));
        assert!(!supported_archive("mihomo.zip"));
        assert!(!supported_archive("mihomo.tar.gz"));
    }
}
