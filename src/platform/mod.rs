#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(any(windows, target_os = "linux")))]
mod other;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(not(any(windows, target_os = "linux")))]
pub use other::*;
#[cfg(windows)]
pub use windows::*;

#[cfg(not(windows))]
pub const HOME_VARS: (&str, &str) = ("HOME", "USERPROFILE");

#[cfg(not(any(windows, target_os = "macos")))]
pub fn config_dir() -> Option<std::path::PathBuf> {
    use std::{
        env,
        path::{Path, PathBuf},
    };
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".config")))
}

#[cfg(not(windows))]
pub fn configure_git(_: &mut std::process::Command) {}

#[cfg(not(windows))]
pub const TRANSPARENT: bool = false;

#[cfg(not(target_os = "linux"))]
pub fn viewport(builder: eframe::egui::ViewportBuilder) -> eframe::egui::ViewportBuilder {
    builder
}
