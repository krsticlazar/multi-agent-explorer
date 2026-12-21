mod explorer;
mod fonts;
mod icons;
mod launcher;
mod motion;
mod overview;
mod theme;
mod tree;
mod widgets;

use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant, SystemTime},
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
    Overview,
}

const REFRESH: Duration = Duration::from_secs(5);

enum ScanError {
    UnreadableFolder,
    Disconnected,
}

pub use launcher::Launcher;

type Refresh = scan::Snapshot<overview::PlanProgress>;

fn stale(age: Duration) -> bool {
    age >= REFRESH * 2
}

pub struct App {
    root: PathBuf,
    refreshes: Receiver<Option<Refresh>>,
    _cancel: mpsc::Sender<()>,
    last_result: Instant,
    has_complete: bool,
    partial: Vec<&'static str>,
    sessions: Vec<Session>,
    plan: Option<overview::PlanProgress>,
    last_refresh: Option<SystemTime>,
    scan_error: Option<ScanError>,
    selected: Option<(Provider, String)>,
    filters: explorer::List,
    tab: Tab,
}

impl App {
    pub fn new(root: PathBuf) -> Self {
        let (refreshes, cancel) = scan::run(root.clone(), REFRESH, overview::read_plan);
        Self {
            root,
            refreshes,
            _cancel: cancel,
            last_result: Instant::now(),
            has_complete: false,
            partial: Vec::new(),
            sessions: Vec::new(),
            plan: None,
            last_refresh: None,
            scan_error: None,
            selected: None,
            filters: explorer::List::default(),
            tab: if cfg!(debug_assertions) {
                match std::env::var("MAX_TAB").as_deref() {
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

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            // The project, not the app, is the title: users read it to see which folder is open.
            let project_width = (ui.available_width() - 200.0).max(0.0);
            ui.allocate_ui_with_layout(
                egui::vec2(project_width, ui.spacing().interact_size.y),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add(
                        Label::new(RichText::new(self.folder_name()).size(theme::TITLE_SIZE))
                            .truncate(),
                    )
                    .on_hover_text(self.root.to_string_lossy());
                },
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(time) = self.last_refresh {
                    let clock = |time| {
                        let offset = localtime::utc_offset(time);
                        localtime::clock(localtime::seconds(time, offset), offset)
                    };
                    // The UI repaints every second, so the current time ticks; the scan time is on hover.
                    ui.label(RichText::new(clock(SystemTime::now())).monospace().weak())
                        .on_hover_text(format!("Last refresh {}", clock(time)));
                }
                if self.scan_error.is_some() {
                    ui.label(RichText::new("Refresh error").color(theme::FAILED));
                } else if stale(self.last_result.elapsed()) {
                    ui.label(RichText::new("Stale").color(theme::FAILED));
                } else if !self.partial.is_empty() {
                    ui.label(RichText::new("Partial").color(theme::FAILED));
                } else if self.last_refresh.is_some() {
                    ui.label("Live");
                    dot(ui, theme::RUNNING);
                } else {
                    ui.label(RichText::new("Scanning").weak());
                }
            });
        });
        ui.add(
            Label::new(
                RichText::new(self.root.to_string_lossy())
                    .monospace()
                    .size(12.0)
                    .weak(),
            )
            .truncate(),
        );
        if !self.partial.is_empty() {
            ui.colored_label(
                theme::FAILED,
                format!("Incomplete scan ({})", self.partial.join(", ")),
            );
        }
        ui.add_space(f32::from(theme::PANEL));
        ui.horizontal(|ui| {
            self.tabs(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.counts(ui));
        });
    }

    /// Right-to-left: the caller lays these out from the right edge.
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
        for (status, value) in [Status::Completed, Status::Idle, Status::Running]
            .into_iter()
            .zip(counts.into_iter().rev())
        {
            ui.label(RichText::new(count(value)).monospace());
            ui.label(RichText::new(status.label()).color(theme::status_color(status)));
            dot(ui, theme::status_color(status));
            ui.add_space(f32::from(theme::ROW));
        }
        ui.label(RichText::new(count(self.sessions.len())).monospace());
        ui.label(RichText::new("Sessions").weak());
    }

    fn tabs(&mut self, ui: &mut egui::Ui) {
        for (tab, label) in [(Tab::Sessions, "Sessions"), (Tab::Overview, "Overview")] {
            if tab != Tab::Sessions {
                ui.add_space(f32::from(theme::ROW));
            }
            let active = self.tab == tab;
            let text = if active {
                RichText::new(label)
            } else {
                RichText::new(label).weak()
            };
            let response = ui.add(Button::new(text).frame(false));
            if active {
                // An underline on the panel edge marks the open tab.
                let rect = response.rect;
                let y = rect.bottom() + f32::from(theme::ROW) - 1.0;
                ui.painter().line_segment(
                    [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                    egui::Stroke::new(2.0, theme::TEXT_PRIMARY),
                );
            }
            if response.clicked() {
                self.tab = tab;
            }
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        loop {
            match self.refreshes.try_recv() {
                Ok(Some(snapshot)) => {
                    self.partial = snapshot.errors;
                    // Keep the last complete view during transient read failures.
                    if self.partial.is_empty() || !self.has_complete {
                        self.last_result = snapshot.finished;
                        self.has_complete = self.partial.is_empty();
                        self.filters.invalidate();
                        self.sessions = snapshot.sessions;
                        self.plan = snapshot.plan;
                        self.last_refresh = Some(snapshot.time);
                    }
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
        Panel::top("header")
            .frame(
                egui::Frame::new()
                    .fill(theme::BACKGROUND)
                    .inner_margin(egui::Margin {
                        left: theme::PANEL,
                        right: theme::PANEL,
                        top: theme::PANEL,
                        bottom: theme::ROW,
                    }),
            )
            .show(ui, |ui| self.header(ui));
        Panel::bottom("footer")
            .frame(
                egui::Frame::new()
                    .fill(theme::BACKGROUND)
                    .inner_margin(egui::Margin::symmetric(theme::PANEL, theme::ROW)),
            )
            .show(ui, |ui| {
                ui.label(
                    RichText::new(format!(
                        "Local monitoring · Read-only · Refresh {} s",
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
        let list_width = (ui.available_width() * 0.45).max(456.0);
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
                );
            });
        let details = egui::Frame::new()
            .fill(theme::SURFACE)
            .inner_margin(egui::Margin::symmetric(24, theme::PANEL));
        CentralPanel::default().frame(details).show(ui, |ui| {
            explorer::session_details(ui, &self.sessions, self.selected.as_ref())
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overdue_after_two_poll_intervals() {
        assert!(!stale(REFRESH));
        assert!(stale(REFRESH * 2));
    }
}
