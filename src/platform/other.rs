use crate::{claude::LiveRecord, model::ProcState};

#[cfg(target_os = "macos")]
pub fn config_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .map(|home| std::path::Path::new(&home).join("Library/Application Support"))
}

pub fn open_url(url: &str) {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(opener).arg(url).spawn();
}

pub fn process_start(_: &LiveRecord, _: u64) -> Option<ProcState> {
    None
}

pub fn setup_window(_: &eframe::CreationContext<'_>, _: bool) -> bool {
    false
}
