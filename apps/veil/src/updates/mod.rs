//! Native update feeds and the 1.x signed installer policy.
mod backup;
mod download;
mod key;
pub mod notes;
pub mod receipt;
mod service;
pub use service::{Stage, UpdateService};

pub fn attention(cx: &gpui::App) -> bool {
    UpdateService::global(cx).is_some_and(|s| s.read(cx).attention())
}

/// What the status bar says while an update wants attention: a short label,
/// and whether it is a problem.
pub fn status_note(cx: &gpui::App) -> Option<(gpui::SharedString, bool)> {
    let service = UpdateService::global(cx)?;
    let s = service.read(cx);
    if s.completion.as_ref().is_some_and(|c| !c.success) {
        return Some(("Update didn’t finish".into(), true));
    }
    let candidate = s.candidate.as_ref()?;
    Some(match s.stage {
        service::Stage::Downloading => (
            match s.progress {
                Some(p) => format!("Downloading update · {}%", (p * 100.).round() as u32),
                None => "Downloading update…".into(),
            }
            .into(),
            false,
        ),
        service::Stage::ReadyToInstall | service::Stage::Launching => {
            ("Restart to update".into(), false)
        }
        service::Stage::Failed => ("Update failed".into(), true),
        _ => (
            format!("Veil {} is available", candidate.version).into(),
            false,
        ),
    })
}

use anyhow::{ensure, Context};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{Client, Url};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::watch;
pub type UpdateError = anyhow::Error;

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    Stable,
    Beta,
}
impl Channel {
    fn endpoint(self) -> &'static str {
        match self {
            Self::Stable => {
                "https://github.com/ahmad-fatayerji/veil/releases/latest/download/latest.json"
            }
            Self::Beta => {
                "https://raw.githubusercontent.com/ahmad-fatayerji/veil/main/updates/beta.json"
            }
        }
    }
}
// Only debug acceptance can use an isolated loopback HTTPS fixture.
fn endpoint(channel: Channel) -> Result<Url, String> {
    #[cfg(debug_assertions)]
    if std::env::var_os("VEIL_TEST_SETTINGS_DIR").is_some() {
        if let Ok(url) = std::env::var("VEIL_TEST_UPDATE_URL") {
            let url = Url::parse(&url).map_err(|e| e.to_string())?;
            if url.scheme() != "https" || url.host_str() != Some("127.0.0.1") {
                return Err("Updater test feeds must use loopback HTTPS.".into());
            }
            return Ok(url);
        }
    }
    channel.endpoint().parse::<Url>().map_err(|e| e.to_string())
}
fn configure_client(client: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = client
        .https_only(true)
        .connect_timeout(Duration::from_secs(30))
        .retry(reqwest::retry::never());
    #[cfg(debug_assertions)]
    if std::env::var_os("VEIL_TEST_SETTINGS_DIR").is_some() {
        if let Some(path) = std::env::var_os("VEIL_TEST_UPDATE_CA") {
            if let Ok(bytes) = std::fs::read(path) {
                if let Ok(certificate) = reqwest::Certificate::from_pem(&bytes) {
                    return client.add_root_certificate(certificate);
                }
            }
        }
    }
    client
}
fn load_channel(path: &std::path::Path) -> Result<Channel, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|_| "Saved update channel could not be read.".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Channel::Stable),
        Err(e) => Err(e.to_string()),
    }
}
fn save_channel(path: &std::path::Path, channel: Channel) -> Result<(), String> {
    save_json(path, &channel)
}
fn save_json(path: &std::path::Path, value: &impl Serialize) -> Result<(), String> {
    let parent = path.parent().ok_or("Missing settings directory.")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    file.write_all(&serde_json::to_vec(value).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub version: Version,
    pub notes: String,
    pub pub_date: Option<String>,
    pub url: String,
    pub signature: String,
}

#[derive(Deserialize)]
struct Feed {
    version: String,
    notes: Option<String>,
    pub_date: Option<String>,
    platforms: std::collections::HashMap<String, Asset>,
}
#[derive(Deserialize)]
struct Asset {
    url: String,
    signature: String,
}

fn asset_url(url: &str) -> anyhow::Result<Url> {
    let url = Url::parse(url)?;
    ensure!(
        url.scheme() == "https"
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none(),
        "Expected an HTTPS installer URL."
    );
    Ok(url)
}

fn parse(bytes: &[u8], current: &Version) -> anyhow::Result<Option<UpdateInfo>> {
    parse_feed(bytes, current, false)
}

// Only the explicit Stable selection can request an older release.
fn parse_feed(
    bytes: &[u8],
    current: &Version,
    stable_switch: bool,
) -> anyhow::Result<Option<UpdateInfo>> {
    let mut feed: Feed = serde_json::from_slice(bytes).context("Invalid update feed.")?;
    let version = Version::parse(feed.version.strip_prefix('v').unwrap_or(&feed.version))?;
    if let Some(date) = feed.pub_date.as_ref() {
        time::OffsetDateTime::parse(date, &time::format_description::well_known::Rfc3339)?;
    }
    if stable_switch {
        ensure!(version.pre.is_empty(), "Expected a stable release.");
    }
    let rollback =
        stable_switch && !current.pre.is_empty() && version.cmp_precedence(current).is_lt();
    if !rollback && version.cmp_precedence(current).is_le() {
        return Ok(None);
    }
    let asset = feed
        .platforms
        .remove("windows-x86_64")
        .context("Missing Windows x64 installer.")?;
    asset_url(&asset.url)?;
    // Reject malformed metadata before downloading. Only the subsequent
    // verification over the installer authenticates this comment.
    let encoded = STANDARD.decode(asset.signature.trim())?;
    let signature = minisign_verify::Signature::decode(std::str::from_utf8(&encoded)?)?;
    ensure!(
        download::signed_version(&signature) == Some(version.clone()),
        "Missing or mismatched signed version."
    );
    Ok(Some(UpdateInfo {
        version,
        notes: feed.notes.unwrap_or_default(),
        pub_date: feed.pub_date,
        url: asset.url,
        signature: asset.signature.trim().to_owned(),
    }))
}

pub async fn check(channel: Channel, current: &Version) -> Result<Option<UpdateInfo>, UpdateError> {
    match feed_bytes(channel).await? {
        Some(bytes) => parse(&bytes, current),
        None => Ok(None),
    }
}

async fn feed_bytes(channel: Channel) -> anyhow::Result<Option<Vec<u8>>> {
    let url = endpoint(channel).map_err(anyhow::Error::msg)?;
    let mut response = configure_client(Client::builder())
        .timeout(Duration::from_secs(30))
        .build()?
        .get(url)
        .header("Accept", "application/json")
        .send()
        .await?
        .error_for_status()?;
    if response.status() == reqwest::StatusCode::NO_CONTENT {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= 1024 * 1024,
            "Update feed exceeds 1 MiB."
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(Some(bytes))
}

pub async fn download(
    info: &UpdateInfo,
    progress: impl Fn(u64, Option<u64>),
) -> Result<PathBuf, UpdateError> {
    let (_send, cancel) = watch::channel(false);
    let installer = fetch(info, cancel, |n, total, _, _| progress(n, total)).await?;
    Ok(installer.keep()?)
}

async fn fetch(
    info: &UpdateInfo,
    cancel: watch::Receiver<bool>,
    progress: impl FnMut(u64, Option<u64>, u32, Option<u64>),
) -> anyhow::Result<tempfile::TempPath> {
    let client = configure_client(Client::builder()).build()?;
    let bytes = download::transfer(
        &client,
        &asset_url(&info.url)?,
        download::IDLE_TIMEOUT,
        cancel.clone(),
        progress,
    )
    .await
    .map_err(|e| anyhow::Error::msg(e.message()))?;
    let info = info.clone();
    tokio::task::spawn_blocking(move || {
        download::verify(
            &bytes,
            &info.signature,
            key::PUBLIC_KEY,
            &info.version.to_string(),
        )
        .map_err(|e| anyhow::Error::msg(e.message()))?;
        ensure!(!*cancel.borrow(), "Update cancelled.");
        let mut file = tempfile::Builder::new()
            .prefix("Veil-")
            .suffix("-setup.exe")
            .tempfile()?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        Ok(file.into_temp_path())
    })
    .await?
}

pub fn run_installer(path: &Path) -> Result<(), UpdateError> {
    // tauri-plugin-updater 2.13.2 updater.rs:987-1006, config.rs:41-56.
    // Do not replay old invitations or document paths on restart.
    std::process::Command::new(path)
        .args(["/P", "/UPDATE", "/R", "/ARGS"])
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const FEED: &[u8] = include_bytes!("latest-1.0.1.json");
    #[test]
    fn feed_parsing_matches_tauri_format() {
        let info = parse(FEED, &Version::new(1, 0, 0)).unwrap().unwrap();
        assert_eq!(info.version, Version::new(1, 0, 1));
        assert!(info.url.ends_with("Veil_1.0.1_x64-setup.exe"));
        assert!(info.notes.contains("Veil 1.0.1"));
        assert!(info.pub_date.is_some());
    }
    #[test]
    fn only_explicit_switch_from_prerelease_offers_an_older_stable() {
        let beta = Version::parse("1.1.0-beta.2").unwrap();
        assert!(parse(FEED, &beta).unwrap().is_none());
        assert_eq!(
            parse_feed(FEED, &beta, true).unwrap().unwrap().version,
            Version::new(1, 0, 1)
        );
        assert!(parse_feed(FEED, &Version::new(1, 0, 2), true)
            .unwrap()
            .is_none());
        let mut feed: serde_json::Value = serde_json::from_slice(FEED).unwrap();
        feed["version"] = "1.0.1-beta.1".into();
        assert!(parse_feed(&serde_json::to_vec(&feed).unwrap(), &beta, true).is_err());
        feed["version"] = "1.0.0".into();
        assert!(parse_feed(&serde_json::to_vec(&feed).unwrap(), &beta, true).is_err());
    }
    #[test]
    fn lower_version_is_not_an_update() {
        for patch in [1, 2] {
            assert!(parse(FEED, &Version::new(1, 0, patch)).unwrap().is_none())
        }
    }
    #[test]
    fn bad_signature_rejected() {
        let mut feed: serde_json::Value = serde_json::from_slice(FEED).unwrap();
        let current = Version::new(1, 0, 0);
        let info = parse(FEED, &current).unwrap().unwrap();
        assert!(download::verify(b"wrong", &info.signature, key::PUBLIC_KEY, "1.0.1").is_err());
        feed["platforms"]["windows-x86_64"]["signature"] = "broken".into();
        assert!(parse(&serde_json::to_vec(&feed).unwrap(), &current).is_err());
    }
    #[test]
    fn unsigned_version_rejected() {
        let mut feed: serde_json::Value = serde_json::from_slice(FEED).unwrap();
        feed["version"] = "1.0.2".into();
        assert!(parse(&serde_json::to_vec(&feed).unwrap(), &Version::new(1, 0, 0)).is_err());
    }
    #[test]
    fn rejects_insecure_or_incomplete_feed() {
        let mut feed: serde_json::Value = serde_json::from_slice(FEED).unwrap();
        let current = Version::new(1, 0, 0);
        feed["platforms"]["windows-x86_64"]["url"] = "http://example.test/installer.exe".into();
        assert!(parse(&serde_json::to_vec(&feed).unwrap(), &current).is_err());
        feed["platforms"] = serde_json::json!({});
        assert!(parse(&serde_json::to_vec(&feed).unwrap(), &current).is_err());
    }
    #[test]
    fn channels_persist() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("update-channel.json");
        assert_eq!(load_channel(&path).unwrap(), Channel::Stable);
        save_channel(&path, Channel::Beta).unwrap();
        assert_eq!(load_channel(&path).unwrap(), Channel::Beta);
    }
}
