#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

#[allow(dead_code)]
mod claude;
#[allow(dead_code)]
mod codex;
mod localtime;
#[allow(dead_code)]
mod model;
#[allow(dead_code)]
mod proc;
#[allow(dead_code)]
mod scan;
#[allow(dead_code)]
mod starter;
#[allow(dead_code)]
mod status;
mod store;
mod ui;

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

    let folder = env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .or_else(|| {
            env::current_dir()
                .ok()
                .filter(|path| path.join(".runtime").is_dir() || path.join(".git").exists())
        })
        .or_else(|| {
            rfd::FileDialog::new()
                .set_can_create_directories(false)
                .pick_folder()
        });
    let Some(folder) = folder else {
        return Ok(());
    };

    eframe::run_native(
        "Multi-Agent Explorer",
        eframe::NativeOptions {
            viewport: eframe::egui::ViewportBuilder::default()
                .with_inner_size([1280.0, 800.0])
                .with_min_inner_size([680.0, 400.0]),
            ..Default::default()
        },
        Box::new(move |cc| Ok(Box::new(ui::App::new(&cc.egui_ctx, folder)))),
    )
}

// Release builds on Windows have no console (windows_subsystem), so --dump prints nothing there; use a debug build.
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
            "{:?}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\tinput={} cached={} output={} reasoning={}\t{}",
            session.provider,
            field(Some(&session.id)),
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
