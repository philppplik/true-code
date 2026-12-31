//! Release check and verified self-update.
//!
//! `truecode update` compares this build against the newest GitHub release and
//! prints what is newer. It downloads nothing. `truecode update --yes` downloads
//! the raw binary for this platform, verifies its SHA-256 against the release's
//! `SHA256SUMS.txt`, swaps it in and keeps the previous binary as `.old`.
//!
//! A checksum mismatch deletes the download and leaves the installed binary
//! untouched. No verification, no replacement.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context as _;

use crate::sha256;

/// Public repository API for the newest release.
const RELEASE_API: &str = "https://api.github.com/repos/philppplik/true-code/releases/latest";
/// Published checksum list of the newest release.
const CHECKSUMS_URL: &str =
    "https://github.com/philppplik/true-code/releases/latest/download/SHA256SUMS.txt";
/// Public download page, printed so a human can fetch a file by hand.
const RELEASES_PAGE: &str = "https://github.com/philppplik/true-code/releases/latest";
/// Long enough for a slow connection, short enough not to feel hung.
const TIMEOUT: Duration = Duration::from_secs(30);
/// GitHub rejects requests without a user agent.
const USER_AGENT: &str = concat!("truecode/", env!("CARGO_PKG_VERSION"));

/// Name of the release asset for the platform this binary runs on.
///
/// `None` on platforms with no prebuilt binary; the command then says so and
/// points at the build-from-source path instead of downloading the wrong file.
#[must_use]
pub fn asset_name() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("truecode-windows-x64.exe"),
        ("windows", "aarch64") => Some("truecode-windows-arm64.exe"),
        ("linux", "x86_64") => Some("truecode-linux-x64"),
        ("linux", "aarch64") => Some("truecode-linux-arm64"),
        ("macos", "aarch64") => Some("truecode-macos-arm64"),
        ("macos", "x86_64") => Some("truecode-macos-x64"),
        _ => None,
    }
}

/// Parses `v0.2.0` or `0.2.0` into a comparable triple.
#[must_use]
pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let trimmed = text.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

/// Whether `latest` is newer than `current`.
#[must_use]
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

/// Looks up the expected hash for `asset` in a `SHA256SUMS.txt` body.
///
/// Accepts both `"<hash>  <name>"` and `"<hash> *<name>"` (binary-mode marker).
#[must_use]
pub fn expected_hash(sums: &str, asset: &str) -> Option<String> {
    for line in sums.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        if name.trim_start_matches('*') == asset && hash.len() == 64 {
            return Some(hash.to_lowercase());
        }
    }
    None
}

/// Runs `truecode update`.
///
/// Returns whether a newer release exists.
pub fn run(install: bool) -> anyhow::Result<bool> {
    let current = env!("CARGO_PKG_VERSION");
    println!("truecode {current}");

    let release = match fetch_release() {
        Ok(release) => release,
        Err(err) => {
            // Being offline is not a failure of the tool.
            println!("Could not reach GitHub ({err}). No idea whether you are up to date.");
            return Ok(false);
        }
    };

    let latest = release.tag.trim_start_matches(['v', 'V']).to_owned();
    if !is_newer(&release.tag, current) {
        println!("Up to date (newest release: v{latest}).");
        return Ok(false);
    }

    println!("A newer release is available: v{latest} (you have v{current}).");
    if !release.notes.trim().is_empty() {
        println!();
        for line in release.notes.lines().take(12) {
            println!("  {line}");
        }
        if release.notes.lines().count() > 12 {
            println!("  …");
        }
    }
    println!();

    if !install {
        println!("Nothing was downloaded. To install this release:");
        println!("  truecode update --yes");
        println!("Release notes: {RELEASES_PAGE}");
        return Ok(true);
    }

    let Some(asset) = asset_name() else {
        anyhow::bail!(
            "no prebuilt binary exists for {} {} — build from source instead: \
             cargo install --git https://github.com/philppplik/true-code --locked",
            std::env::consts::OS,
            std::env::consts::ARCH
        );
    };
    let Some(url) =
        release.assets.iter().find(|(name, _)| name == asset).map(|(_, url)| url.clone())
    else {
        anyhow::bail!("the release has no asset named `{asset}` — see {RELEASES_PAGE}");
    };

    let sums = http_get_string(CHECKSUMS_URL)
        .context("could not download SHA256SUMS.txt — nothing was changed")?;
    let Some(expected) = expected_hash(&sums, asset) else {
        anyhow::bail!(
            "SHA256SUMS.txt does not list `{asset}` — refusing to install an unverified file"
        );
    };

    println!("Downloading {asset}…");
    let bytes = http_get_bytes(&url).with_context(|| format!("download of {url} failed"))?;
    let actual = sha256::hex_digest(&bytes);
    if actual != expected {
        anyhow::bail!(
            "checksum mismatch for {asset}: expected {expected}, got {actual}. The download was \
             discarded and your installed binary is untouched."
        );
    }
    println!("Checksum verified ({actual}).");

    let backup = replace_current_binary(&bytes)?;
    println!("Updated to truecode v{latest}. Restart truecode to use it.");
    if let Some(backup) = backup {
        println!("Previous binary kept at {}.", backup.display());
    }
    Ok(true)
}

/// What the release API returned, reduced to what this command needs.
#[derive(Debug)]
struct Release {
    tag: String,
    notes: String,
    assets: Vec<(String, String)>,
}

/// Fetches the newest release metadata.
fn fetch_release() -> anyhow::Result<Release> {
    let body = http_get_string(RELEASE_API)?;
    let json: serde_json::Value = serde_json::from_str(&body)?;
    let tag = json
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("GitHub returned no release tag"))?
        .to_owned();
    let notes = json.get("body").and_then(serde_json::Value::as_str).unwrap_or("").to_owned();
    let assets = json
        .get("assets")
        .and_then(serde_json::Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|asset| {
                    let name = asset.get("name")?.as_str()?.to_owned();
                    let url = asset.get("browser_download_url")?.as_str()?.to_owned();
                    Some((name, url))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Release { tag, notes, assets })
}

/// Builds the blocking HTTP client.
fn client() -> anyhow::Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder().timeout(TIMEOUT).user_agent(USER_AGENT).build()?)
}

/// GETs a URL as text.
fn http_get_string(url: &str) -> anyhow::Result<String> {
    Ok(client()?
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()?
        .error_for_status()?
        .text()?)
}

/// GETs a URL as bytes, capped at a sane size for a release binary.
fn http_get_bytes(url: &str) -> anyhow::Result<Vec<u8>> {
    let response = client()?.get(url).send()?.error_for_status()?;
    if let Some(length) = response.content_length()
        && length > 256 * 1024 * 1024
    {
        anyhow::bail!("the download is larger than 256 MB — refusing");
    }
    Ok(response.bytes()?.to_vec())
}

/// Replaces the running executable with `bytes`.
///
/// On Windows a running `.exe` cannot be overwritten, but it can be renamed; the
/// new binary then takes its place and the renamed old one becomes the backup.
/// If anything fails midway the backup is renamed back.
fn replace_current_binary(bytes: &[u8]) -> anyhow::Result<Option<PathBuf>> {
    let exe = std::env::current_exe().context("cannot locate the running truecode binary")?;
    let backup = PathBuf::from(format!("{}.old", exe.display()));
    let staging = PathBuf::from(format!("{}.new", exe.display()));

    std::fs::write(&staging, bytes)
        .with_context(|| format!("cannot write {}", staging.display()))?;
    #[cfg(unix)]
    set_executable(&staging)?;

    let _ = std::fs::remove_file(&backup);
    if let Err(err) = std::fs::rename(&exe, &backup) {
        let _ = std::fs::remove_file(&staging);
        return Err(err).with_context(|| format!("cannot move {} aside", exe.display()));
    }

    if let Err(err) = std::fs::rename(&staging, &exe) {
        // Put the old binary back so a failed update never leaves no program.
        let _ = std::fs::rename(&backup, &exe);
        let _ = std::fs::remove_file(&staging);
        return Err(err)
            .with_context(|| format!("cannot install the new binary at {}", exe.display()));
    }

    Ok(Some(backup))
}

/// Marks a staged binary executable on Unix. Windows uses the file extension.
#[cfg(unix)]
fn set_executable(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_numerically_not_lexically() {
        assert!(is_newer("v0.10.0", "0.2.0"));
        assert!(is_newer("v0.2.1", "0.2.0"));
        assert!(!is_newer("v0.2.0", "0.2.0"));
        assert!(!is_newer("v0.1.9", "0.2.0"));
        assert!(is_newer("1.0.0", "0.9.9"));
    }

    #[test]
    fn pre_release_suffixes_do_not_break_parsing() {
        assert_eq!(parse_version("v0.2.0-rc.1"), Some((0, 2, 0)));
        assert_eq!(parse_version("garbage"), None);
    }

    #[test]
    fn the_checksum_is_found_with_either_separator() {
        let hash = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let sums = format!(
            "aaaa  other.zip\n{hash}  truecode-linux-x64\n{hash} *truecode-windows-x64.exe\n"
        );
        assert_eq!(expected_hash(&sums, "truecode-linux-x64").as_deref(), Some(hash));
        assert_eq!(expected_hash(&sums, "truecode-windows-x64.exe").as_deref(), Some(hash));
        assert_eq!(expected_hash(&sums, "missing"), None);
    }

    #[test]
    fn a_short_hash_is_not_a_checksum() {
        assert_eq!(expected_hash("abcd  truecode-linux-x64\n", "truecode-linux-x64"), None);
    }

    #[test]
    fn the_asset_name_matches_the_current_platform() {
        let name = asset_name().expect("this platform has a prebuilt asset");
        assert!(name.starts_with("truecode-"));
    }
}
