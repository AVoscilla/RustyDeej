//! Minimal update checker: queries the GitHub Releases API for the latest
//! published version and compares it against the version this binary was
//! built with. When a newer release exists, the UI offers to open the
//! release page in the browser so the user can download and install it.

use std::process::Command;
use std::time::Duration;

use serde::Deserialize;

/// Version of this binary, baked in at compile time from `Cargo.toml`.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// GitHub's "latest release" endpoint (skips drafts and prereleases).
const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/AVoscilla/RustyDeej/releases/latest";

/// Outcome of an update check, ready to render in the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    /// No check has run yet.
    Unknown,
    /// A check is in flight.
    Checking,
    /// The running binary is at least as new as the latest release.
    UpToDate { version: String },
    /// A newer release exists; `url` is its GitHub release page.
    Available { version: String, url: String },
    /// The check failed (offline, rate-limited, no releases, ...).
    Failed(String),
}

/// Subset of GitHub's release object that we care about.
#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: String,
}

/// Query GitHub for the latest release and compare it with [`CURRENT_VERSION`].
pub async fn check_latest_release() -> Result<UpdateStatus, String> {
    let client = reqwest::Client::builder()
        .user_agent(format!("rustydeej-app/{}", CURRENT_VERSION))
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|err| format!("Could not build HTTP client: {err}"))?;

    let response = client
        .get(LATEST_RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|err| format!("Network error: {err}"))?;

    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Err("No releases have been published yet".to_string());
    }

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        // GitHub returns a JSON `{ "message": ... }` body on errors (e.g. rate limits).
        let detail = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|value| {
                value
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .map(String::from)
            })
            .unwrap_or_else(|| body.chars().take(120).collect());
        return Err(format!("GitHub API error {status}: {detail}"));
    }

    let release: GitHubRelease = response
        .json()
        .await
        .map_err(|err| format!("Could not parse GitHub response: {err}"))?;

    let latest_tag = release.tag_name.trim();
    let latest = semver::Version::parse(latest_tag.trim_start_matches('v'))
        .map_err(|_| format!("Latest release tag '{latest_tag}' is not valid semver"))?;
    let current = semver::Version::parse(CURRENT_VERSION)
        .map_err(|err| format!("Cannot parse current version '{CURRENT_VERSION}': {err}"))?;

    if latest > current {
        Ok(UpdateStatus::Available {
            version: release.tag_name,
            url: release.html_url,
        })
    } else {
        Ok(UpdateStatus::UpToDate {
            version: release.tag_name,
        })
    }
}

/// Version comparison logic, unit-testable without network access.
#[cfg(test)]
mod tests {
    use super::*;

    fn compare(current: &str, tag: &str) -> bool {
        let latest = semver::Version::parse(tag.trim_start_matches('v')).unwrap();
        let current = semver::Version::parse(current).unwrap();
        latest > current
    }

    #[test]
    fn newer_tag_is_an_update() {
        assert!(compare("0.1.0", "v0.1.4"));
        assert!(compare("0.1.4", "v0.2.0"));
        assert!(compare("0.9.9", "v0.10.0")); // numeric, not lexicographic
    }

    #[test]
    fn same_or_older_tag_is_not_an_update() {
        assert!(!compare("0.1.4", "v0.1.4"));
        assert!(!compare("0.1.4", "v0.1.3"));
        assert!(!compare("1.0.0", "v0.9.9"));
    }

    /// Hits the live GitHub API. Run manually with:
    /// `cargo test -p rustydeej-app -- --ignored`
    #[tokio::test]
    #[ignore]
    async fn live_check_against_github() {
        let status = check_latest_release().await.expect("live check failed");
        println!("current v{CURRENT_VERSION} -> {status:?}");
    }
}

/// Open a URL in the user's default browser (best effort, per platform).
pub fn open_url(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn()?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(url).spawn()?;
    }
    Ok(())
}
