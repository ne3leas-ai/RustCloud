use anyhow::Result;
use serde::Deserialize;
use std::path::PathBuf;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_API_URL: &str =
    "https://api.github.com/repos/ne3leas-ai/RustCloud/releases/latest";

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub version: String,
    pub download_url: Option<String>,
    pub asset_name: Option<String>,
    pub html_url: String,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

pub fn parse_semver(v: &str) -> (u32, u32, u32) {
    let clean = v.trim().trim_start_matches(['v', 'V']);
    let mut parts = clean.split('.').map(|p| {
        p.chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u32>()
            .unwrap_or(0)
    });
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

pub fn is_newer_version(remote: &str, current: &str) -> bool {
    parse_semver(remote) > parse_semver(current)
}

pub async fn check_for_update(http: &reqwest::Client) -> Result<Option<UpdateInfo>> {
    let resp = http
        .get(RELEASES_API_URL)
        .header("User-Agent", format!("RustCloud/{CURRENT_VERSION}"))
        .send()
        .await?
        .error_for_status()?;

    let release: GhRelease = resp.json().await?;
    if !is_newer_version(&release.tag_name, CURRENT_VERSION) {
        return Ok(None);
    }

    let picked = release.assets.into_iter().find(|a| {
        let lower = a.name.to_ascii_lowercase();
        if cfg!(target_os = "windows") {
            lower.ends_with(".exe") && lower.contains("setup")
        } else {
            lower.contains("linux") && (lower.contains("x64") || lower.contains("x86_64"))
        }
    });

    let (download_url, asset_name) = match picked {
        Some(a) => (Some(a.browser_download_url), Some(a.name)),
        None => (None, None),
    };

    Ok(Some(UpdateInfo {
        version: release.tag_name,
        download_url,
        asset_name,
        html_url: release.html_url,
    }))
}

pub async fn download_and_launch_update(
    http: &reqwest::Client,
    url: &str,
    asset_name: &str,
) -> Result<PathBuf> {
    let bytes = http
        .get(url)
        .header("User-Agent", format!("RustCloud/{CURRENT_VERSION}"))
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;

    let dest = std::env::temp_dir().join(asset_name);
    std::fs::write(&dest, &bytes)?;

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new(&dest).spawn()?;
    }

    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&dest)?.permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&dest, perms)?;
    }

    Ok(dest)
}
