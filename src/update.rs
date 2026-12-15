//! Updates from the GitHub releases: the latest release's version, and its
//! binary for this machine, which replaces the running one.

use gtk::glib;
use std::io::Read;
use std::path::PathBuf;

// The release page, not the API: it redirects to the latest tag and has no
// rate limit (the API allows 60 calls an hour per address, shared by a whole
// office).
const RELEASES: &str = "https://github.com/tuzkituan/fern/releases";

pub struct Release {
    pub version: String,
    url: String,
}

pub enum Outcome {
    UpToDate,
    Available(Release),
    Installed(String),
    Failed(String),
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// A build run from a Cargo target folder is updated with Git, not here.
pub fn is_dev_build() -> bool {
    std::env::current_exe().is_ok_and(|p| p.components().any(|c| c.as_os_str() == "target"))
}

/// Installed by a .deb, .rpm or Arch package: the package manager updates it.
pub fn is_packaged() -> bool {
    std::env::current_exe().is_ok_and(|p| p.starts_with("/usr"))
}

fn parse(v: &str) -> Vec<u32> {
    v.trim_start_matches('v').split('.').map(|n| n.parse().unwrap_or(0)).collect()
}

fn latest() -> Result<Option<Release>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().max_redirects(0).build().into();
    let r = agent.get(&format!("{RELEASES}/latest")).header("User-Agent", "fern").call().map_err(|e| e.to_string())?;
    // No release yet: no redirect to a tag.
    let Some(tag) = r.headers().get("location").and_then(|l| l.to_str().ok()).and_then(|l| l.split_once("/releases/tag/")).map(|(_, t)| t.to_string())
    else {
        return Ok(None);
    };
    if parse(&tag) <= parse(current()) {
        return Ok(None);
    }
    let url = format!("{RELEASES}/download/{tag}/fern-{}-linux", std::env::consts::ARCH);
    Ok(Some(Release { version: tag.trim_start_matches('v').to_string(), url }))
}

/// Downloads the release beside the running binary, then swaps it in.
fn install(r: &Release) -> Result<String, String> {
    if is_dev_build() {
        return Err("This is a development build: update it with git pull and cargo build".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let tmp: PathBuf = exe.with_file_name(".fern-update");
    let mut bytes = Vec::new();
    ureq::get(&r.url)
        .header("User-Agent", "fern")
        .call()
        .map_err(|e| match e {
            ureq::Error::StatusCode(404) => format!("Fern {} has no build for {}", r.version, std::env::consts::ARCH),
            e => e.to_string(),
        })?
        .into_body()
        .into_reader()
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let write = || -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(&tmp, &bytes)?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&tmp, &exe)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Could not replace {}: {e}", exe.display())
    })?;
    Ok(r.version.clone())
}

fn in_background(work: impl FnOnce() -> Outcome + Send + 'static, done: impl FnOnce(Outcome) + 'static) {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(work());
    });
    glib::spawn_future_local(async move {
        if let Ok(o) = rx.recv().await {
            done(o);
        }
    });
}

/// Looks for a newer release; with `install`, also installs it.
pub fn check(install_it: bool, done: impl FnOnce(Outcome) + 'static) {
    in_background(
        move || match latest() {
            Ok(None) => Outcome::UpToDate,
            Ok(Some(r)) if install_it => match install(&r) {
                Ok(v) => Outcome::Installed(v),
                Err(e) => Outcome::Failed(e),
            },
            Ok(Some(r)) => Outcome::Available(r),
            Err(e) => Outcome::Failed(e),
        },
        done,
    );
}

pub fn install_release(r: Release, done: impl FnOnce(Outcome) + 'static) {
    in_background(
        move || match install(&r) {
            Ok(v) => Outcome::Installed(v),
            Err(e) => Outcome::Failed(e),
        },
        done,
    );
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn compares_versions_by_number() {
        assert!(parse("v0.10.0") > parse("0.9.1"));
        assert!(parse("v0.2.0") > parse("0.1.0"));
        assert!(parse("0.2.0") <= parse("v0.2.0"));
    }
}
