//! Self-update. One startup check of the latest GitHub release; after the user approves, a
//! download next to the exe, SHA-256 and minisign (Ed25519) verification, and an in-place
//! replacement of the running exe. Only Windows x86-64 has release assets, so `check` returns
//! `None` elsewhere; parsing and verification stay platform independent.
//!
//! Contract (owned by the orchestrator, keep signatures stable):
//! - `check()` blocking, on a short-lived thread, `None` on any error or when there is nothing to do.
//! - `install()` blocking, on a short-lived thread; `Ok(())` means the new version runs and has
//!   confirmed its start, so the caller must close this process's window now.
#![cfg_attr(not(windows), allow(dead_code))]
// TEMP(skeleton): removed at integration once the UI calls check and install.
#![allow(dead_code)]

#[cfg(windows)]
pub mod windows;

use std::{fmt, path::Path};

/// The running version; the only version source.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Minisign Ed25519 public key (the base64 line of `minisign.pub`) that signs `SHA256SUMS.txt`.
/// OWNER-TODO: empty until the owner creates the production key (docs/RELEASING.md). With an
/// empty key, release builds never check for updates and make no network request.
pub const RELEASE_PUBLIC_KEY: &str = "";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl Version {
    /// Stable `MAJOR.MINOR.PATCH`, optional leading `v`; pre-release or build suffixes are rejected.
    pub fn parse(text: &str) -> Option<Self> {
        let _ = text;
        None
    }

    pub fn current() -> Self {
        Self::parse(CURRENT).expect("Cargo.toml version is MAJOR.MINOR.PATCH")
    }
}

/// A newer, validated release with every asset the update needs.
#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    /// GitHub release page, opened by "View release notes".
    pub page_url: String,
    /// `max-<ver>-windows-x86_64.exe`.
    pub asset_name: String,
    pub asset_url: String,
    pub asset_size: u64,
    /// GitHub's `digest` field (`sha256:<hex>`), when present.
    pub asset_digest: Option<[u8; 32]>,
    pub sums_url: String,
    pub signature_url: String,
}

/// Steps the dialog shows while `install` runs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Progress {
    Downloading { done: u64, total: Option<u64> },
    Verifying,
    PreparingRestart,
    Updating,
}

/// Blocking startup check. `None` when updates are disabled, offline, up to date, rate limited,
/// on any HTTP or metadata error, or on a platform without release assets.
pub fn check() -> Option<Release> {
    None
}

/// Blocking: download, verify, then replace this exe and restart (Windows). `reopen` is the
/// workspace folder the new process opens. Errors are readable sentences for the dialog.
pub fn install(
    release: &Release,
    reopen: Option<&Path>,
    progress: &dyn Fn(Progress),
) -> Result<(), String> {
    let _ = (release, reopen, progress);
    Err("Automatic updates are available on Windows only.".to_owned())
}
