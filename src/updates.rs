use std::{
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

use serde_json::Value;
use sha2::{Digest, Sha256};

const REPOSITORY: &str = "SkylerWallace/rePoser";
const ASSET: &str = "rePoser.exe";
const MAX_ASSET: u64 = 128 * 1024 * 1024;
pub const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    Update,
    #[default]
    Check,
    Manual,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Update, Self::Check, Self::Manual];
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Update => "Update automatically",
            Self::Check => "Check automatically",
            Self::Manual => "Manual",
        })
    }
}

impl std::str::FromStr for Mode {
    type Err = ();
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "Update automatically" => Ok(Self::Update),
            "Check automatically" => Ok(Self::Check),
            "Manual" => Ok(Self::Manual),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Release {
    pub tag: String,
    url: String,
    sha256: String,
    size: u64,
}

#[derive(Debug, Clone)]
pub struct Prepared(Arc<tempfile::TempPath>);

pub struct Install {
    pub prepared: Prepared,
    pub restart: bool,
}

pub type Handoff = Arc<Mutex<Option<Install>>>;

#[derive(Debug, Clone)]
pub enum Message {
    Check(bool),
    Checked(Result<Option<Release>, String>, bool),
    Install,
    Downloaded(Result<Prepared, String>, bool),
    Restart(Option<iced::window::Id>),
    ApplyWhenIdle,
}

#[derive(Default)]
pub struct Controls {
    pub release: Option<Release>,
    pub prepared: Option<Prepared>,
    pub busy: bool,
    pub restart_requested: bool,
    pub status: String,
}

fn github() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .user_agent(concat!("rePoser/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .redirects(4)
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(180))
        .build()
}

pub fn check() -> Result<Option<Release>, String> {
    let response = github()
        .get(&format!(
            "https://api.github.com/repos/{REPOSITORY}/releases/latest"
        ))
        .set("Accept", "application/vnd.github+json")
        .call();
    let response = match response {
        Err(ureq::Error::Status(404, _)) => return Ok(None),
        response => response.map_err(|error| error.to_string())?,
    };
    let mut data = Vec::new();
    response
        .into_reader()
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() > 2 * 1024 * 1024 {
        return Err("Release metadata is too large".into());
    }
    let data = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    parse_release(&data, env!("CARGO_PKG_VERSION"))
}

fn stable_version(tag: &str) -> Option<[u32; 3]> {
    let mut parts = tag.strip_prefix('v').unwrap_or(tag).split('.');
    let mut version = [0; 3];
    for component in &mut version {
        let part = parts.next()?;
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        *component = part.parse().ok()?;
    }
    parts.next().is_none().then_some(version)
}

fn parse_release(data: &Value, current: &str) -> Result<Option<Release>, String> {
    if data["draft"].as_bool() != Some(false) || data["prerelease"].as_bool() != Some(false) {
        return Ok(None);
    }
    let tag = data["tag_name"].as_str().ok_or("Missing release version")?;
    let latest = stable_version(tag).ok_or("Invalid stable release version")?;
    let current = stable_version(current).ok_or("Invalid installed version")?;
    if latest <= current {
        return Ok(None);
    }

    let url = format!("https://github.com/{REPOSITORY}/releases/download/{tag}/{ASSET}");
    let asset = data["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|asset| {
            asset["name"].as_str() == Some(ASSET)
                && asset["browser_download_url"].as_str() == Some(&url)
        })
        .ok_or("The release has no standalone rePoser.exe")?;
    let sha256 = asset["digest"]
        .as_str()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or("The release is missing a valid SHA-256 digest")?;
    let size = asset["size"]
        .as_u64()
        .filter(|size| (1..=MAX_ASSET).contains(size))
        .ok_or("Invalid update size")?;
    Ok(Some(Release {
        tag: tag.into(),
        url,
        sha256: sha256.to_ascii_lowercase(),
        size,
    }))
}

pub fn download(release: Release) -> Result<Prepared, String> {
    let response = github()
        .get(&release.url)
        .call()
        .map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(release.size + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 != release.size
        || format!("{:x}", Sha256::digest(&bytes)) != release.sha256
        || !bytes.starts_with(b"MZ")
    {
        return Err("The download did not match the published executable".into());
    }

    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let directory = exe.parent().ok_or("Executable folder is unavailable")?;
    let mut file = tempfile::Builder::new()
        .prefix(".reposer-update-")
        .tempfile_in(directory)
        .map_err(|e| format!("Cannot write to the rePoser folder. {e}"))?;
    file.write_all(&bytes)
        .and_then(|()| file.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    Ok(Prepared(Arc::new(file.into_temp_path())))
}

pub fn install(prepared: &Prepared, exe: &Path) -> io::Result<PathBuf> {
    // Windows allows renaming a running executable on the same volume.
    let backup = exe.with_extension("exe.reposer-backup");
    fs::rename(exe, &backup)?;
    let staged: &Path = prepared.0.as_ref().as_ref();
    if let Err(error) = fs::rename(staged, exe) {
        return Err(restore(exe, &backup, error));
    }
    Ok(backup)
}

fn restore(exe: &Path, backup: &Path, error: io::Error) -> io::Error {
    match fs::rename(backup, exe) {
        Ok(()) => error,
        Err(rollback) => io::Error::other(format!(
            "{error}. Could not restore the previous executable from {}. {rollback}",
            backup.display()
        )),
    }
}

pub fn restart(exe: &Path, backup: &Path) -> io::Result<()> {
    Command::new(exe)
        .args(env::args_os().skip(1))
        .spawn()
        .map(|_| ())
        .map_err(|error| restore(exe, backup, error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_a_newer_stable_release_with_the_verified_standalone_asset() {
        let mut release = serde_json::json!({
            "draft": false,
            "prerelease": false,
            "tag_name": "v0.10.0",
            "assets": [{
                "name": "rePoser.exe",
                "browser_download_url": format!("https://github.com/{REPOSITORY}/releases/download/v0.10.0/{ASSET}"),
                "size": 30_000_000,
                "digest": format!("sha256:{}", "a".repeat(64))
            }]
        });
        assert!(parse_release(&release, "0.9.0").unwrap().is_some());
        assert!(parse_release(&release, "0.10.0").unwrap().is_none());
        assert!(parse_release(&release, "0.11.0").unwrap().is_none());
        release["prerelease"] = true.into();
        assert!(parse_release(&release, "0.9.0").unwrap().is_none());
        release["prerelease"] = false.into();
        release["assets"][0]["digest"] = Value::Null;
        assert!(parse_release(&release, "0.9.0").is_err());
        release["assets"][0]["browser_download_url"] = "https://example.org/rePoser.exe".into();
        assert!(parse_release(&release, "0.9.0").is_err());
    }

    #[test]
    fn keeps_the_previous_executable_and_restores_it_if_the_swap_fails() {
        let directory = tempfile::tempdir().unwrap();
        let exe = directory.path().join(ASSET);
        fs::write(&exe, "previous").unwrap();
        let file = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
        fs::write(file.path(), "replacement").unwrap();
        let backup = install(&Prepared(Arc::new(file.into_temp_path())), &exe).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), b"previous");
        assert_eq!(fs::read(&exe).unwrap(), b"replacement");

        let staged = tempfile::NamedTempFile::new_in(directory.path())
            .unwrap()
            .into_temp_path();
        fs::remove_file(&staged).unwrap();
        assert!(install(&Prepared(Arc::new(staged)), &exe).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"replacement");
    }
}
