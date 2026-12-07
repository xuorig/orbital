//! Newer releases: finding out that there is one, and installing it.
//!
//! Both go through `curl`, as install.sh does, so that orbital needs no
//! HTTPS client of its own.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;
use std::{env, fs};

use anyhow::{Context, Result, bail, ensure};

const RELEASES: &str = "https://github.com/xuorig/orbital/releases";
const INSTALLER: &str = "https://raw.githubusercontent.com/xuorig/orbital/main/install.sh";

/// The version of this build.
const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// How long the latest release is remembered before GitHub is asked again.
const REMEMBERED_FOR: Duration = Duration::from_secs(24 * 60 * 60);

/// The latest release, when it is newer than this build. GitHub is asked at
/// most once a day; in between, the answer comes from a file. Nothing is
/// printed, so this is safe to call while the screen is drawn.
pub fn available() -> Option<String> {
    let latest = remembered().or_else(|| {
        let latest = latest(Stdio::null()).ok()?;
        remember(&latest);
        Some(latest)
    })?;
    is_newer(&latest, CURRENT).then_some(latest)
}

/// Installs the latest release over this build, by running install.sh.
pub fn install() -> Result<()> {
    let latest = latest(Stdio::inherit()).context("Could not find the latest release")?;
    if !is_newer(&latest, CURRENT) {
        println!("orbital {CURRENT} is the latest release.");
        return Ok(());
    }

    let program = env::current_exe().context("Could not find where orbital is installed")?;
    let dir = program.parent().context("Could not find where orbital is installed")?;

    // The script is downloaded whole before any of it runs.
    let script = Command::new("curl")
        .args(["-fsSL", "--max-time", "30", INSTALLER])
        .stderr(Stdio::inherit())
        .output()
        .context("Could not run curl")?;
    ensure!(script.status.success(), "Could not download {INSTALLER}");
    let script = String::from_utf8(script.stdout).context("install.sh is not text")?;

    let status = Command::new("sh")
        .args(["-c", &script])
        .env("ORBITAL_INSTALL_DIR", dir)
        // Updating means the latest release, whatever was installed first.
        .env_remove("ORBITAL_VERSION")
        .status()
        .context("Could not run sh")?;
    ensure!(status.success(), "install.sh failed");
    remember(&latest);
    Ok(())
}

/// Asks GitHub for the version of the latest release. The address of the
/// latest release redirects to its tag, so the headers are all that is read.
/// `errors` is where curl's complaints go.
fn latest(errors: Stdio) -> Result<String> {
    let output = Command::new("curl")
        .args(["-fsSI", "--max-time", "10", "-o", "/dev/null", "-w", "%{redirect_url}"])
        .arg(format!("{RELEASES}/latest"))
        .stdin(Stdio::null())
        .stderr(errors)
        .output()
        .context("Could not run curl")?;
    ensure!(output.status.success(), "Could not reach {RELEASES}");
    let address = String::from_utf8_lossy(&output.stdout);
    match version_in(address.trim()) {
        Some(version) => Ok(version.to_string()),
        None => bail!("{RELEASES} has no release yet"),
    }
}

/// The version at the end of a release's address, such as `0.2.0` in
/// `…/releases/tag/v0.2.0`.
fn version_in(address: &str) -> Option<&str> {
    let (_, version) = address.rsplit_once("/tag/v")?;
    numbers(version).map(|_| version)
}

/// Whether `version` comes after `current`. A version that isn't three
/// numbers is never newer.
fn is_newer(version: &str, current: &str) -> bool {
    match (numbers(version), numbers(current)) {
        (Some(version), Some(current)) => version > current,
        _ => false,
    }
}

/// The three numbers of a version such as `0.2.0`.
fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.split('.').map(|part| part.parse().ok());
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(numbers)
}

/// The latest release as it was last heard of, if that was recent enough.
fn remembered() -> Option<String> {
    let file = memory()?;
    let age = fs::metadata(&file).ok()?.modified().ok()?.elapsed().ok()?;
    if age > REMEMBERED_FOR {
        return None;
    }
    let version = fs::read_to_string(file).ok()?;
    let version = version.trim();
    numbers(version).map(|_| version.to_string())
}

/// Keeps the latest release for next time. Failing to only means that
/// GitHub is asked again.
fn remember(version: &str) {
    let Some(file) = memory() else {
        return;
    };
    if let Some(dir) = file.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(file, format!("{version}\n"));
}

/// The file the latest release is remembered in. When it was written is
/// when GitHub was last asked.
fn memory() -> Option<PathBuf> {
    let set = |name| env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let cache = set("XDG_CACHE_HOME").or_else(|| Some(set("HOME")?.join(".cache")))?;
    Some(cache.join("orbital").join("latest-release"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_version_from_a_release_address() {
        let address = "https://github.com/xuorig/orbital/releases/tag/v0.12.3";
        assert_eq!(version_in(address), Some("0.12.3"));
        // With no release, the address redirects nowhere, or to the list.
        assert_eq!(version_in(""), None);
        assert_eq!(version_in("https://github.com/xuorig/orbital/releases"), None);
        assert_eq!(version_in("https://github.com/xuorig/orbital/releases/tag/vnext"), None);
    }

    #[test]
    fn compares_versions_by_their_numbers() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("0.10.0", "0.9.0"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
    }

    #[test]
    fn a_version_that_is_not_three_numbers_is_never_newer() {
        assert!(!is_newer("2.0", "0.1.0"));
        assert!(!is_newer("2.0.0.1", "0.1.0"));
        assert!(!is_newer("2.0.0-beta", "0.1.0"));
        assert!(!is_newer("", "0.1.0"));
    }
}
