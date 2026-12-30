//! Update UI: one startup check on a thread, a quiet indicator in the menu bar and a modal that
//! asks, then shows the install steps. The frame loop only does `try_recv`; all network and disk
//! work stays in `crate::update` on two short-lived threads.

use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

use eframe::egui::{self, Align, Layout, ProgressBar, RichText, Spinner};

use super::{explorer, icons, theme, widgets};
use crate::update::{self, Progress, Release};

const MIB: u64 = 1024 * 1024;
#[cfg(target_os = "linux")]
const NOTICE: &str = "MAX will restart this window. Other MAX windows will keep using the old version \
until you restart them. Your workspaces and running coding agents will not be affected.";
#[cfg(not(target_os = "linux"))]
const NOTICE: &str = "MAX will close its open windows, install the update and restart automatically. \
Your workspaces and running coding agents will not be affected.";

enum Msg {
    Progress(Progress),
    Done(Result<(), String>),
}

enum Stage {
    Ask,
    Installing(Progress),
    Failed(String),
}

pub struct Updater {
    check: Option<Receiver<Option<Release>>>,
    release: Option<Release>,
    open: bool,
    stage: Stage,
    install: Option<Receiver<Msg>>,
}

impl Updater {
    /// With `enabled`, starts the one check; it never repeats.
    pub fn new(ctx: &egui::Context, enabled: bool) -> Self {
        let check = enabled.then(|| {
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            thread::spawn(move || {
                let _ = tx.send(update::check());
                ctx.request_repaint();
            });
            rx
        });
        Self {
            check,
            release: None,
            open: false,
            stage: Stage::Ask,
            install: None,
        }
    }

    /// Frame-loop side: collect what the threads sent. Closes the window once the new version runs.
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.check {
            match rx.try_recv() {
                Ok(release) => {
                    self.release = release;
                    self.check = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.check = None,
            }
        }
        while let Some(rx) = &self.install {
            match rx.try_recv() {
                Ok(Msg::Progress(progress)) => self.stage = Stage::Installing(progress),
                Ok(Msg::Done(Ok(()))) => {
                    self.install = None;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Ok(Msg::Done(Err(error))) => {
                    self.install = None;
                    self.stage = Stage::Failed(error);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.install = None;
                    self.stage = Stage::Failed("The update stopped unexpectedly.".to_owned());
                }
            }
        }
        // The updater must stay alive to roll back an unconfirmed start.
        #[cfg(target_os = "linux")]
        if self.install.is_some() && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
    }

    /// Right end of the menu bar; nothing until a release is known.
    pub fn indicator(&mut self, ui: &mut egui::Ui) {
        let Some(release) = &self.release else {
            return;
        };
        // The other menus leave little room in the smallest window at 150%.
        let label = if ui.available_width() < 170.0 {
            "Update"
        } else {
            "Update available"
        };
        let response = widgets::ghost_button(ui, Some(icons::UPDATE), label)
            .on_hover_text(format!("MAX {} is available", release.version));
        if response.clicked() {
            self.open = true;
        }
    }

    pub fn dialog(&mut self, ctx: &egui::Context, reopen: Option<&Path>) {
        let Some(release) = self.release.clone().filter(|_| self.open) else {
            return;
        };
        let mut start = false;
        let mut close = false;
        let out = egui::Modal::new(egui::Id::unique("update-dialog"))
            .frame(widgets::dialog_frame())
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.spacing_mut().item_spacing.y = theme::S1;
                match &self.stage {
                    Stage::Ask => {
                        widgets::dialog_title(ui, icons::UPDATE, theme::ACCENT, "Update available");
                        ui.add_space(theme::S4);
                        widgets::property_row(ui, "Current version", |ui| {
                            mono(ui, update::CURRENT)
                        });
                        widgets::property_row(ui, "Latest version", |ui| {
                            mono(ui, &release.version.to_string());
                        });
                        let platform = if cfg!(target_os = "linux") {
                            "Linux x64"
                        } else {
                            "Windows x64"
                        };
                        widgets::property_row(ui, "Platform", |ui| text(ui, platform));
                        widgets::property_row(ui, "Download size", |ui| {
                            text(ui, &size(release.asset_size));
                        });
                        ui.add_space(theme::S3);
                        ui.label(RichText::new(NOTICE).color(theme::TEXT_SECONDARY));
                        ui.add_space(theme::S4);
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                start =
                                    widgets::primary_button(ui, None, "Update & restart").clicked();
                                if widgets::button(
                                    ui,
                                    Some(icons::EXTERNAL_LINK),
                                    "View release notes",
                                )
                                .clicked()
                                {
                                    explorer::open_url(&release.page_url);
                                }
                                close = widgets::button(ui, None, "Later").clicked();
                            });
                        });
                    }
                    Stage::Installing(progress) => {
                        widgets::dialog_title(ui, icons::UPDATE, theme::ACCENT, "Updating MAX");
                        ui.add_space(theme::S4);
                        progress_view(ui, *progress);
                        #[cfg(target_os = "linux")]
                        {
                            ui.add_space(theme::S3);
                            text(ui, "You can close this window when the update finishes.");
                        }
                    }
                    Stage::Failed(error) => {
                        widgets::dialog_title(ui, icons::ALERT, theme::FAILED, "Update failed");
                        ui.add_space(theme::S3);
                        ui.label(RichText::new(error).color(theme::TEXT_PRIMARY));
                        ui.add_space(theme::S4);
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                close = widgets::button(ui, None, "Close").clicked();
                            });
                        });
                    }
                }
            });
        // Esc and a click outside act as Later or Close, but never while installing.
        let installing = matches!(self.stage, Stage::Installing(_));
        if !installing && (close || out.should_close()) {
            self.open = false;
            self.stage = Stage::Ask;
        }
        if start && !installing {
            self.start(ctx, release, reopen.map(Path::to_path_buf));
        }
    }

    fn start(&mut self, ctx: &egui::Context, release: Release, reopen: Option<PathBuf>) {
        // A close can also arrive on the frame that starts the worker, after poll.
        #[cfg(target_os = "linux")]
        if ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.stage = Stage::Installing(Progress::Downloading {
            done: 0,
            total: Some(release.asset_size).filter(|total| *total > 0),
        });
        self.install = Some(rx);
        thread::spawn(move || {
            let progress = |progress| {
                let _ = tx.send(Msg::Progress(progress));
                ctx.request_repaint();
            };
            let result = update::install(&release, reopen.as_deref(), &progress);
            let _ = tx.send(Msg::Done(result));
            ctx.request_repaint();
        });
    }
}

fn mono(ui: &mut egui::Ui, value: &str) {
    ui.label(RichText::new(value).monospace().color(theme::TEXT_PRIMARY));
}

fn text(ui: &mut egui::Ui, value: &str) {
    ui.label(RichText::new(value).color(theme::TEXT_PRIMARY));
}

fn progress_view(ui: &mut egui::Ui, progress: Progress) {
    let (label, detail, fraction) = match progress {
        Progress::Downloading { done, total } => {
            let total = total.filter(|total| *total > 0);
            (
                "Downloading",
                transferred(done, total),
                total.map(|total| (done as f32 / total as f32).clamp(0.0, 1.0)),
            )
        }
        Progress::Verifying => ("Verifying", String::new(), None),
        Progress::PreparingRestart => ("Preparing restart", String::new(), None),
        Progress::Updating => ("Updating", String::new(), None),
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::S2;
        if fraction.is_none() {
            ui.add(Spinner::new().size(14.0).color(theme::ACCENT));
        }
        text(ui, label);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(detail)
                    .monospace()
                    .color(theme::TEXT_SECONDARY),
            );
        });
    });
    if let Some(fraction) = fraction {
        ui.add_space(theme::S1);
        ui.add(
            ProgressBar::new(fraction)
                .desired_width(ui.available_width())
                .desired_height(8.0)
                .fill(theme::ACCENT)
                .corner_radius(theme::R_PILL)
                .animate(false),
        );
    }
}

/// "8.6 MB" (1 MB = 1024 KB, as Windows Explorer counts); under 1 MB in whole KB.
fn size(bytes: u64) -> String {
    if bytes >= MIB {
        format!("{:.1} MB", bytes as f64 / MIB as f64)
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

/// "3.1 of 8.6 MB" with a known total (the unit is named once), "3.1 MB" without.
fn transferred(done: u64, total: Option<u64>) -> String {
    let Some(total) = total else {
        return size(done);
    };
    // Both counts in the total's unit, so a start under 1 MB still reads "0.4 of 8.6 MB".
    if total >= MIB {
        format!("{:.1} of {}", done as f64 / MIB as f64, size(total))
    } else {
        format!("{} of {}", done.div_ceil(1024), size(total))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn close_waits_for_worker_even_when_progress_lags_behind_swap() {
        let ctx = egui::Context::default();
        let mut updater = Updater::new(&ctx, false);
        let (tx, rx) = mpsc::channel();
        updater.install = Some(rx);
        let mut close = || {
            let mut input = egui::RawInput::default();
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .events
                .push(egui::ViewportEvent::Close);
            let output = ctx.run_logic(&input, |ctx| updater.poll(ctx));
            output
                .viewport_commands
                .into_values()
                .flatten()
                .any(|cmd| matches!(cmd, egui::ViewportCommand::CancelClose))
        };
        for step in [
            Progress::Downloading {
                done: 0,
                total: None,
            },
            Progress::Verifying,
            Progress::PreparingRestart,
            Progress::Updating,
        ] {
            tx.send(Msg::Progress(step)).unwrap();
            assert!(close());
        }
        tx.send(Msg::Done(Err("rolled back".into()))).unwrap();
        assert!(!close());
    }

    #[test]
    fn sizes_use_mb_from_one_mb_up_and_kb_below() {
        assert_eq!(size(9_000_000), "8.6 MB");
        assert_eq!(size(MIB), "1.0 MB");
        assert_eq!(size(1), "1 KB");
        assert_eq!(size(500 * 1024), "500 KB");
    }

    #[test]
    fn transferred_names_the_unit_once_and_never_invents_a_total() {
        assert_eq!(transferred(3_250_000, Some(9_000_000)), "3.1 of 8.6 MB");
        assert_eq!(transferred(0, Some(9_000_000)), "0.0 of 8.6 MB");
        assert_eq!(transferred(3_250_000, None), "3.1 MB");
        assert_eq!(transferred(2048, Some(500 * 1024)), "2 of 500 KB");
        assert_eq!(transferred(500_000, Some(9_000_000)), "0.5 of 8.6 MB");
    }
}
