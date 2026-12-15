mod explorer;
mod launcher;
mod overview;
mod theme;
mod tree;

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

const REFRESH: Duration = Duration::from_secs(5);

enum ScanError {
    UnreadableFolder,
    Disconnected,
}

pub use launcher::Launcher;

type Refresh = (Vec<Session>, SystemTime, Option<overview::PlanProgress>);

pub struct App {
    root: PathBuf,
    refreshes: Receiver<Option<Refresh>>,
    sessions: Vec<Session>,
    plan: Option<overview::PlanProgress>,
    last_refresh: Option<SystemTime>,
    utc_offset: Option<i64>,
    scan_error: Option<ScanError>,
    selected: Option<(Provider, String)>,
    filters: explorer::Filters,
    tab: Tab,
}

impl App {
    pub fn new(root: PathBuf) -> Self {
        let (scan_tx, scan_rx) = mpsc::channel();
        let (refresh_tx, refreshes) = mpsc::channel();
        scan::run(root.clone(), scan_tx, REFRESH);

        // The scanner publishes only a session list. Check folder readability
        // alongside each snapshot, outside the UI thread.
        let scan_root = root.clone();
        thread::spawn(move || {
            for sessions in scan_rx {
                let refresh = fs::read_dir(&scan_root)
                    .ok()
                    .map(|_| (sessions, SystemTime::now(), overview::read_plan(&scan_root)));
                if refresh_tx.send(refresh).is_err() {
                    break;
                }
            }
        });

        Self {
            root,
            refreshes,
            sessions: Vec::new(),
            plan: None,
            last_refresh: None,
            utc_offset: None,
            scan_error: None,
            selected: None,
            filters: explorer::Filters::default(),
            tab: if cfg!(debug_assertions) {
                match std::env::var("MAX_TAB").as_deref() {
                    Ok("tree") => Tab::FamilyTree,
                    Ok("overview") => Tab::Overview,
                    _ => Tab::Sessions,
                }
            } else {
                Tab::Sessions
            },
        }
    }

    pub(super) fn folder_name(&self) -> String {
        self.root
            .file_name()
            .unwrap_or_else(|| self.root.as_os_str())
            .to_string_lossy()
            .into_owned()
    }

    fn header(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            // The project, not the app, is the title: users read it to see which folder is open.
            let project_width = (ui.available_width() - 180.0).max(0.0);
            ui.allocate_ui_with_layout(
                egui::vec2(project_width, ui.spacing().interact_size.y),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add(
                        Label::new(RichText::new(self.folder_name()).size(theme::TITLE_SIZE))
                            .truncate(),
                    )
                    .on_hover_text(self.root.to_string_lossy());
                    ui.add(
                        Label::new(
                            RichText::new(self.root.to_string_lossy())
                                .monospace()
                                .weak(),
                        )
                        .truncate(),
                    );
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
                Ok(Some((sessions, time, plan))) => {
                    self.sessions = sessions;
                    self.plan = plan;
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
                RichText::new(format!(
                    "Local monitoring | Read-only | Refresh {} s",
                    REFRESH.as_secs()
                ))
                .small()
                .weak(),
            );
        });

        let body = egui::Frame::new()
            .fill(theme::BACKGROUND)
            .inner_margin(theme::PANEL);
        if self.tab == Tab::Overview {
            CentralPanel::default().frame(body).show(ui, |ui| {
                overview::overview(ui, &self.sessions, self.plan.as_ref());
            });
            return;
        }
        let list_width = (ui.available_width() * 0.45).max(360.0);
        Panel::left("session_list")
            .exact_size(list_width)
            .frame(body)
            .show(ui, |ui| {
                if self.tab == Tab::Sessions {
                    explorer::session_list(
                        ui,
                        &self.sessions,
                        &self.root,
                        self.scan_error.as_ref().map_or(Ok(self.last_refresh), Err),
                        &mut self.selected,
                        &mut self.filters,
                        self.utc_offset,
                    );
                } else {
                    tree::family_tree(ui, &self.sessions, &mut self.selected);
                }
            });
        CentralPanel::default().frame(body).show(ui, |ui| {
            explorer::session_details(ui, &self.sessions, self.selected.as_ref(), self.utc_offset)
        });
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
