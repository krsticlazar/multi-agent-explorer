#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod claude;
mod codex;
#[cfg(windows)]
mod drag;
mod localtime;
mod model;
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

    #[cfg(windows)]
    if let Err(message) = update::windows::startup(updated) {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Info)
            .set_title("Multi-Agent Explorer")
            .set_description(message)
            .show();
        return Ok(());
    }

    // Mica needs an alpha surface; some OpenGL drivers cannot make one, so retry opaque once.
    let mut result = run(folder.clone(), cfg!(windows), updated);
    if cfg!(windows) && result.is_err() {
        result = run(folder, false, updated);
    }
    // Release builds have no console, so a failed window start would otherwise close silently.
    if let Err(error) = &result {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Multi-Agent Explorer")
            .set_description(format!(
                "MAX could not start its window. It needs a graphics driver with OpenGL 2.0 or newer.\n\n{error}"
            ))
            .show();
    }
    result
}

fn run(folder: Option<PathBuf>, transparent: bool, updated: bool) -> eframe::Result {
    eframe::run_native(
        "Multi-Agent Explorer",
        eframe::NativeOptions {
            viewport: eframe::egui::ViewportBuilder::default()
                .with_inner_size([960.0, 680.0])
                .with_min_inner_size([680.0, 400.0])
                .with_transparent(transparent)
                .with_icon(
                    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
                        .expect("embedded icon.png is a valid PNG"),
                ),
            ..Default::default()
        },
        Box::new(move |cc| {
            #[cfg(windows)]
            drag::install(cc);
            // Windows 11 Mica; any error (older Windows) leaves glass off.
            #[cfg(windows)]
            let glass = transparent && window_vibrancy::apply_mica(cc, Some(true)).is_ok();
            #[cfg(not(windows))]
            let glass = false;
            #[cfg_attr(not(windows), allow(unused_mut))]
            let mut launcher = ui::Launcher::new(&cc.egui_ctx, folder, glass, !updated);
            // The window is still hidden here, and a first frame that crashes must not count.
            #[cfg(windows)]
            {
                launcher.after_first_frame = Some(if updated {
                    update::windows::confirm_started
                } else {
                    update::windows::remove_old_exe
                });
            }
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
