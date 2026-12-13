mod explorer;
mod theme;

use std::{
    fs,
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, SystemTime},
};

use eframe::egui::{self, Align, Button, CentralPanel, Label, Layout, Panel, RichText};

use crate::{
    localtime,
    model::{Provider, Session, Status},
    scan,
    status::display_status,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Sessions,
    FamilyTree,
    Overview,
}

enum ScanError {
    UnreadableFolder,
    Disconnected,
}

pub struct App {
    root: PathBuf,
    refreshes: Receiver<Option<(Vec<Session>, SystemTime)>>,
    sessions: Vec<Session>,
    last_refresh: Option<SystemTime>,
    utc_offset: Option<i64>,
    scan_error: Option<ScanError>,
    selected: Option<(Provider, String)>,
    filters: explorer::Filters,
    tab: Tab,
}

impl App {
    pub fn new(ctx: &egui::Context, root: PathBuf) -> Self {
        theme::apply(ctx);
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1280.0, 800.0)));

        let (scan_tx, scan_rx) = mpsc::channel();
        let (refresh_tx, refreshes) = mpsc::channel();
        scan::run(root.clone(), scan_tx, Duration::from_secs(5));

        // The scanner publishes only a session list. Check folder readability
        // alongside each snapshot, outside the UI thread.
        let scan_root = root.clone();
        thread::spawn(move || {
            for sessions in scan_rx {
                let refresh = fs::read_dir(&scan_root)
                    .ok()
                    .map(|_| (sessions, SystemTime::now()));
                if refresh_tx.send(refresh).is_err() {
                    break;
                }
            }
        });

        Self {
            root,
            refreshes,
            sessions: Vec::new(),
            last_refresh: None,
            utc_offset: None,
            scan_error: None,
            selected: None,
            filters: explorer::Filters::default(),
            tab: Tab::Sessions,
        }
    }

    fn header(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("[MAX]").monospace().size(theme::TITLE_SIZE));
            ui.label(RichText::new("Multi-Agent Explorer").size(theme::TITLE_SIZE));
            ui.add_space(theme::SECTION - theme::INLINE);
            let folder = self
                .root
                .file_name()
                .unwrap_or_else(|| self.root.as_os_str())
                .to_string_lossy();
            let project_width = (ui.available_width() - 180.0).max(0.0);
            ui.allocate_ui_with_layout(
                egui::vec2(project_width, ui.spacing().interact_size.y),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add(
                        Label::new(RichText::new(format!("Project: {folder}")).weak()).truncate(),
                    )
                    .on_hover_text(self.root.to_string_lossy());
                },
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(time) = self.last_refresh {
                    let clock = localtime::clock(
                        localtime::seconds(time, self.utc_offset),
                        self.utc_offset,
                    );
                    ui.label(RichText::new(clock).monospace().size(12.0));
                }
                if self.scan_error.is_some() {
                    ui.label(RichText::new("Refresh error").color(theme::FAILED));
                } else if self.last_refresh.is_some() {
                    ui.label("LIVE");
                    dot(ui, theme::RUNNING);
                } else {
                    ui.label(RichText::new("Scanning").weak());
                }
            });
        });
    }

    fn counts(&self, ui: &mut egui::Ui) {
        let mut counts = [0; 3];
        for session in &self.sessions {
            match display_status(session) {
                Status::Running => counts[0] += 1,
                Status::Idle => counts[1] += 1,
                Status::Completed => counts[2] += 1,
                _ => {}
            }
        }
        let count = |value: usize| {
            if self.scan_error.is_some() || self.last_refresh.is_none() {
                "n/a".to_owned()
            } else {
                value.to_string()
            }
        };
        ui.horizontal(|ui| {
            ui.label("Sessions");
            ui.label(RichText::new(count(self.sessions.len())).strong());
            for (status, value) in [Status::Running, Status::Idle, Status::Completed]
                .into_iter()
                .zip(counts)
            {
                ui.add_space(theme::SECTION - theme::INLINE);
                status_label(ui, status);
                ui.label(RichText::new(count(value)).strong());
            }
        });
    }

    fn tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (tab, label) in [
                (Tab::Sessions, "Sessions"),
                (Tab::FamilyTree, "Family Tree"),
                (Tab::Overview, "Overview"),
            ] {
                if ui.add(Button::selectable(self.tab == tab, label)).clicked() {
                    self.tab = tab;
                }
            }
        });
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        loop {
            match self.refreshes.try_recv() {
                Ok(Some((sessions, time))) => {
                    self.sessions = sessions;
                    self.last_refresh = Some(time);
                    // shortcut: offset is read once per refresh; DST edge minutes may be off, upgrade if it matters
                    self.utc_offset = localtime::utc_offset();
                    self.scan_error = None;
                }
                Ok(None) => self.scan_error = Some(ScanError::UnreadableFolder),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.scan_error = Some(ScanError::Disconnected);
                    break;
                }
            }
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let strip = egui::Frame::new()
            .fill(theme::SURFACE)
            .inner_margin(egui::Margin::symmetric(theme::PANEL, theme::ROW));
        Panel::top("header")
            .frame(strip)
            .show(ui, |ui| self.header(ui));
        Panel::top("counts")
            .frame(strip)
            .show(ui, |ui| self.counts(ui));
        Panel::top("tabs").frame(strip).show(ui, |ui| self.tabs(ui));
        Panel::bottom("footer").frame(strip).show(ui, |ui| {
            ui.label(
                RichText::new("Local monitoring | Read-only | Refresh 5 s")
                    .small()
                    .weak(),
            );
        });

        let body = egui::Frame::new()
            .fill(theme::BACKGROUND)
            .inner_margin(theme::PANEL);
        if self.tab == Tab::Sessions {
            let list_width = ui.available_width() * 0.45;
            Panel::left("session_list")
                .exact_size(list_width)
                .frame(body)
                .show(ui, |ui| {
                    explorer::session_list(
                        ui,
                        &self.sessions,
                        &self.root,
                        self.scan_error.as_ref().map_or(Ok(self.last_refresh), Err),
                        &mut self.selected,
                        &mut self.filters,
                        self.utc_offset,
                    );
                });
            CentralPanel::default().frame(body).show(ui, |ui| {
                explorer::session_details(
                    ui,
                    &self.sessions,
                    self.selected.as_ref(),
                    self.utc_offset,
                )
            });
        } else {
            CentralPanel::default().frame(body).show(ui, |ui| {
                ui.label(RichText::new("Coming in a later version").weak());
            });
        }
    }
}

fn dot(ui: &mut egui::Ui, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(6.0, 6.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.0, color);
}

fn status_label(ui: &mut egui::Ui, status: Status) {
    let color = theme::status_color(status);
    dot(ui, color);
    ui.add(
        Label::new(RichText::new(status.label()).color(color))
            .wrap_mode(egui::TextWrapMode::Extend),
    );
}
