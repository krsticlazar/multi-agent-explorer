#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod claude;
mod codex;
mod localtime;
mod model;
mod platform;
mod proc;
mod scan;
mod starter;
mod status;
mod store;
mod ui;
mod update;

use std::{env, path::PathBuf};

fn main() -> eframe::Result {
    if env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--dump")) {
        if let Some(folder) = env::args_os().nth(2) {
            dump(PathBuf::from(folder));
        } else {
            eprintln!("Usage: max --dump <project-root>");
        }
        return Ok(());
    }

    // `--updated` marks the restart after a self-update: confirm the start, skip the update check.
    let mut args = env::args_os().skip(1).peekable();
    let updated = args.next_if(|arg| arg == "--updated").is_some();
    // A folder argument opens that dashboard directly; otherwise start on the workspace list.
    let folder = args.next().map(PathBuf::from);

    if let Err(message) = update::startup(updated) {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Info)
            .set_title("Multi-Agent Explorer")
            .set_description(message)
            .show();
        return Ok(());
    }

    // Mica needs an alpha surface; some OpenGL drivers cannot make one, so retry opaque once.
    let mut result = run(folder.clone(), platform::TRANSPARENT, updated);
    if platform::TRANSPARENT && result.is_err() {
        result = run(folder, false, updated);
    }
    if let Err(error) = &result {
        #[cfg(target_os = "linux")]
        let message = format!(
            "MAX could not start its window. Run it in a Wayland or X11 desktop session with OpenGL 2.0 or newer.\n\n{error}"
        );
        #[cfg(not(target_os = "linux"))]
        let message = format!(
            "MAX could not start its window. It needs a graphics driver with OpenGL 2.0 or newer.\n\n{error}"
        );
        // The same display failure can prevent the Linux error dialog from opening.
        #[cfg(target_os = "linux")]
        eprintln!("{message}");
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Multi-Agent Explorer")
            .set_description(message)
            .show();
    }
    result
}

fn run(folder: Option<PathBuf>, transparent: bool, updated: bool) -> eframe::Result {
    eframe::run_native(
        "Multi-Agent Explorer",
        eframe::NativeOptions {
            viewport: platform::viewport(
                eframe::egui::ViewportBuilder::default()
                    .with_inner_size([960.0, 680.0])
                    .with_min_inner_size([680.0, 400.0])
                    .with_transparent(transparent)
                    .with_icon(
                        eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
                            .expect("embedded icon.png is a valid PNG"),
                    ),
            ),
            ..Default::default()
        },
        Box::new(move |cc| {
            let glass = platform::setup_window(cc, transparent);
            let mut launcher = ui::Launcher::new(&cc.egui_ctx, folder, glass, !updated);
            // The window is still hidden here, and a first frame that crashes must not count.
            launcher.after_first_frame = update::after_first_frame(updated);
            Ok(Box::new(launcher))
        }),
    )
}

// Release builds on Windows have no console (windows_subsystem): --dump output shows only when piped or redirected.
fn dump(folder: PathBuf) {
    fn field(value: Option<&str>) -> String {
        value.unwrap_or("-").replace(['\t', '\r', '\n'], " ")
    }

    let mut scanner = scan::Scanner::new(folder);
    let start = std::time::Instant::now();
    scanner.tick();
    eprintln!("Scanner first tick: {:.2?}", start.elapsed());
    let start = std::time::Instant::now();
    let sessions = scanner.tick();
    eprintln!("Scanner second tick: {:.2?}", start.elapsed());
    for session in sessions {
        let tokens = &session.tokens;
        let count = |value: Option<u64>| value.map_or_else(|| "-".to_owned(), |n| n.to_string());
        println!(
            "{:?}\t{}\tparent={}\t{}\t{}\t{}\t{}\t{}\t{}\tinput={} cached={} output={} reasoning={}\t{}",
            session.provider,
            field(Some(&session.id)),
            field(session.parent_id.as_deref()),
            field(session.name.as_deref()),
            field(session.role.as_deref()),
            field(session.model.as_deref()),
            field(session.effort.as_deref()),
            status::display_status(&session).label(),
            field(session.task_id.as_deref()),
            count(tokens.input),
            count(tokens.cached_input),
            count(tokens.output),
            count(tokens.reasoning),
            field(session.cwd.as_deref()),
        );
    }
}
