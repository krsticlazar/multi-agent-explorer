mod docs;
mod explorer;
mod fonts;
mod icons;
mod launcher;
mod motion;
mod overview;
mod theme;
mod tree;
mod update;
mod widgets;

use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant, SystemTime},
};

use eframe::egui::{self, Align, CentralPanel, Label, Layout, Panel, RichText};

use crate::{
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

/// Session list panel width in pt: the widest realistic collapsed parent row plus its frames.
/// Measured with the bundled fonts, the row is 617.7 pt: a 20 pt chevron slot, the 302.4 pt line
/// "Claude Code · claude-sonnet-5-5 · 2026-12-15 16:09:15", an 8 pt gap and a 287.3 pt right
/// cluster (12 edge, 97.8 "Rate Limited" pill, 16, 74.3 "99 subagents", 16, 49.3 "1 running",
/// 12, 10 lamp). The frames add 56 pt (16 + 6 panel margins, 2 x 17 glass margin and stroke).
/// "N need attention" is not in that sum: it shows only where the line above stays whole, else
/// as lamp and number, which can still clip that line when every other value is at its widest.
const LIST_WIDTH: f32 = 676.0;
/// The list gives way to the details pane below this panel width, down to `LIST_MIN_WIDTH`.
const DETAILS_MIN_WIDTH: f32 = 280.0;
const LIST_MIN_WIDTH: f32 = 456.0;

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
    scanned: bool,
    scan_error: Option<ScanError>,
    selected: Option<(Provider, String)>,
    filters: explorer::List,
    tab: Tab,
}

impl App {
    pub fn new(ctx: &egui::Context, root: PathBuf) -> Self {
        let ctx = ctx.clone();
        let (refreshes, cancel) =
            scan::run(root.clone(), REFRESH, overview::read_plan, move || {
                ctx.request_repaint();
            });
        Self {
            root,
            refreshes,
            _cancel: cancel,
            last_result: Instant::now(),
            has_complete: false,
            partial: Vec::new(),
            sessions: Vec::new(),
            plan: None,
            scanned: false,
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

    fn take(&mut self, snapshot: Refresh) {
        self.partial = snapshot.errors;
        // Keep the last complete view during transient read failures, but not past the stale
        // limit: a lasting error must not freeze the rows.
        if self.partial.is_empty() || !self.has_complete || stale(self.last_result.elapsed()) {
            self.last_result = snapshot.finished;
            self.has_complete = self.partial.is_empty();
            self.filters.invalidate();
            self.sessions = snapshot.sessions;
            self.plan = snapshot.plan;
            self.scanned = true;
        }
        self.scan_error = None;
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(problem) = self.problem() {
                    ui.colored_label(theme::FAILED, problem);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    // The project, not the app, is the title: users read it to see which folder is open.
                    ui.add(
                        Label::new(
                            RichText::new(self.folder_name())
                                .font(fonts::semibold(theme::TITLE))
                                .color(theme::TEXT_PRIMARY),
                        )
                        .truncate(),
                    )
                    .on_hover_text(self.root.to_string_lossy());
                });
            });
        });
        ui.add(
            Label::new(
                RichText::new(self.root.to_string_lossy())
                    .monospace()
                    .color(theme::TEXT_TERTIARY),
            )
            .truncate(),
        );
        if !self.partial.is_empty() {
            ui.colored_label(
                theme::FAILED,
                format!("Incomplete scan ({})", self.partial.join(", ")),
            );
        }
        ui.add_space(theme::S3);
        ui.horizontal(|ui| {
            widgets::tabs(
                ui,
                "main_tabs",
                &mut self.tab,
                &[
                    (Tab::Sessions, icons::SESSIONS, "Sessions"),
                    (Tab::Overview, icons::OVERVIEW, "Overview"),
                ],
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.counts(ui));
        });
    }

    /// Shown only when the session data can no longer be trusted; a healthy scan stays silent.
    fn problem(&self) -> Option<&'static str> {
        if self.scan_error.is_some() {
            Some("Refresh error")
        } else {
            (self.scanned && stale(self.last_result.elapsed())).then_some("Stale")
        }
    }

    /// Sessions that need the user; 0 while the data cannot be trusted.
    fn attention(&self) -> usize {
        if self.scan_error.is_some() || !self.scanned {
            return 0;
        }
        let now = SystemTime::now();
        let sessions = self.sessions.iter();
        sessions
            .filter(|session| explorer::needs_attention(session, now))
            .count()
    }

    /// Right-to-left parent: the strip sits flush right.
    fn counts(&mut self, ui: &mut egui::Ui) {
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
            if self.scan_error.is_some() || !self.scanned {
                "n/a".to_owned()
            } else {
                value.to_string()
            }
        };
        let attention = self.attention();
        let words = explorer::attention_words(attention);
        let extra = if attention > 0 {
            widgets::lamp_toggle_width(ui, &words) + theme::S3
        } else {
            0.0
        };
        // Beside the tabs, the full strip needs about 430 pt; below that keep lamps and values.
        let compact = ui.available_width() < 440.0 + extra;
        // The compact strip needs about 230 pt; with less than that beside the words, drop them too.
        let short = ui.available_width() < 260.0 + extra;
        let on = self.filters.attention_only();
        let mut clicked = false;
        right_aligned(ui, "counts", |ui| {
            ui.spacing_mut().item_spacing.x = theme::S3;
            widgets::stat(ui, None, &count(self.sessions.len()), "sessions");
            for (status, value) in [Status::Running, Status::Idle, Status::Completed]
                .into_iter()
                .zip(counts)
            {
                let label = status.label();
                ui.scope(|ui| {
                    widgets::stat(
                        ui,
                        Some(theme::status_color(status)),
                        &count(value),
                        if compact { "" } else { label },
                    );
                })
                .response
                .on_hover_text(label);
            }
            if attention > 0 {
                let text = if short {
                    attention.to_string()
                } else {
                    words.clone()
                };
                let color = theme::status_color(Status::Waiting);
                let button = widgets::lamp_toggle(ui, color, &text, &words, on);
                clicked = button.clicked();
                if short {
                    button.on_hover_text(&words);
                }
            }
        });
        if clicked {
            // From Overview the click opens the list, so it never turns the filter off unseen.
            let on = !on || self.tab == Tab::Overview;
            self.filters.set_attention_only(on);
            self.tab = Tab::Sessions;
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        loop {
            match self.refreshes.try_recv() {
                Ok(Some(snapshot)) => self.take(snapshot),
                Ok(None) => self.scan_error = Some(ScanError::UnreadableFolder),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.scan_error = Some(ScanError::Disconnected);
                    break;
                }
            }
        }
        // The scanner wakes the window after each scan; this only catches a scanner that stopped.
        ctx.request_repaint_after(REFRESH * 2);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let transparent = egui::Frame::NONE;
        Panel::top("header")
            .show_separator_line(false)
            .frame(transparent.inner_margin(egui::Margin {
                left: theme::M4,
                right: theme::M4,
                top: theme::M2,
                bottom: theme::M3,
            }))
            .show(ui, |ui| self.header(ui));
        Panel::bottom("footer")
            .show_separator_line(false)
            .frame(transparent.inner_margin(egui::Margin::symmetric(theme::M4, theme::M2)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::S2;
                    ui.label(
                        RichText::new(icons::SHIELD)
                            .font(fonts::icon(theme::SMALL))
                            .color(theme::TEXT_TERTIARY),
                    );
                    ui.label(
                        RichText::new(format!(
                            "Local monitoring · Read-only · Refresh {} s · v{}",
                            REFRESH.as_secs(),
                            crate::update::CURRENT
                        ))
                        .small()
                        .color(theme::TEXT_TERTIARY),
                    );
                });
            });

        // Fades the body in when the tab changes; it only scales opacity, so clicks are not delayed.
        let fade = motion::fade(ui.ctx(), ui.make_persistent_id("tab_fade"), self.tab as u64);
        if self.tab == Tab::Overview {
            CentralPanel::default()
                .frame(transparent.inner_margin(egui::Margin {
                    left: theme::M4,
                    right: theme::M4,
                    top: 0,
                    bottom: theme::M4,
                }))
                .show(ui, |ui| {
                    ui.multiply_opacity(fade);
                    overview::overview(ui, &self.sessions, self.plan.as_ref());
                });
            return;
        }
        let list_width = LIST_WIDTH
            .min(ui.available_width() - DETAILS_MIN_WIDTH)
            .max(LIST_MIN_WIDTH);
        let half_gap = theme::M3 / 2;
        Panel::left("session_list")
            .show_separator_line(false)
            .exact_size(list_width)
            .frame(transparent.inner_margin(egui::Margin {
                left: theme::M4,
                right: half_gap,
                top: 0,
                bottom: theme::M4,
            }))
            .show(ui, |ui| {
                ui.multiply_opacity(fade);
                widgets::glass(ui, egui::Margin::same(theme::M4), |ui| {
                    ui.set_min_size(ui.available_size());
                    explorer::session_list(
                        ui,
                        &self.sessions,
                        &self.root,
                        self.scan_error.as_ref().map_or(Ok(self.scanned), Err),
                        &mut self.selected,
                        &mut self.filters,
                    );
                });
            });
        CentralPanel::default()
            .frame(transparent.inner_margin(egui::Margin {
                left: half_gap,
                right: theme::M4,
                top: 0,
                bottom: theme::M4,
            }))
            .show(ui, |ui| {
                ui.multiply_opacity(fade);
                widgets::glass(ui, egui::Margin::same(theme::M4), |ui| {
                    ui.set_min_size(ui.available_size());
                    explorer::session_details(ui, &self.sessions, &mut self.selected);
                });
            });
    }
}

/// Lays `add` out left-to-right flush with the right edge of a right-to-left parent, using the
/// width measured last frame (the first frame draws it once at zero width and repaints).
fn right_aligned<R>(
    ui: &mut egui::Ui,
    salt: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let id = ui.make_persistent_id(salt);
    let width = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
    let free = ui.available_rect_before_wrap();
    let rect = egui::Rect::from_min_size(
        egui::pos2(free.right() - width, free.top()),
        egui::vec2(width, free.height()),
    );
    let out = ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
        add,
    );
    let measured = out.response.rect.width();
    if (measured - width).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(id, measured));
        ui.request_repaint();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ProcState, Session, Tokens, TurnState};

    pub(super) fn app() -> App {
        App {
            root: PathBuf::from("example"),
            refreshes: mpsc::channel().1,
            _cancel: mpsc::channel().0,
            last_result: Instant::now(),
            has_complete: false,
            partial: Vec::new(),
            sessions: Vec::new(),
            plan: None,
            scanned: false,
            scan_error: None,
            selected: None,
            filters: explorer::List::default(),
            tab: Tab::Sessions,
        }
    }

    fn session(id: &str) -> Session {
        Session {
            provider: Provider::Codex,
            id: id.into(),
            name: None,
            role: None,
            model: None,
            effort: None,
            cwd: None,
            git_branch: None,
            parent_id: None,
            task_id: None,
            start: None,
            last_activity: None,
            tokens: Tokens::default(),
            proc_state: Default::default(),
            turn_state: Default::default(),
            task_state: None,
        }
    }

    fn snapshot(ids: &[&str], errors: &[&'static str]) -> Refresh {
        Refresh {
            sessions: ids.iter().map(|id| session(id)).collect(),
            plan: None,
            finished: Instant::now(),
            errors: errors.to_vec(),
        }
    }

    /// One frame of the header in a window `width` wide; returns every accessible node.
    fn header_frame(
        ctx: &egui::Context,
        app: &mut App,
        width: f32,
        events: Vec<egui::Event>,
    ) -> Vec<(egui::accesskit::NodeId, egui::accesskit::Node)> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 480.0),
            )),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            Panel::top("header")
                .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(theme::M4, 0)))
                .show(ui, |ui| app.header(ui));
        });
        out.textures_delta.clear();
        out.platform_output.accesskit_update.unwrap().nodes
    }

    /// The bounds of the node named `name`, and whether it is pressed.
    fn node(
        nodes: &[(egui::accesskit::NodeId, egui::accesskit::Node)],
        name: &str,
    ) -> Option<(egui::Rect, bool)> {
        let (_, node) = nodes
            .iter()
            .find(|(_, node)| node.label().or(node.value()) == Some(name))?;
        let b = node.bounds().unwrap();
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32),
            egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        let pressed = node.toggled() == Some(egui::accesskit::Toggled::True);
        Some((rect, pressed))
    }

    fn context() -> egui::Context {
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        theme::apply(&ctx);
        ctx.enable_accesskit();
        ctx
    }

    pub(super) fn crowded(groups: &[(usize, ProcState, TurnState)]) -> App {
        let mut app = app();
        app.scanned = true;
        for &(count, proc_state, turn_state) in groups {
            for _ in 0..count {
                app.sessions.push(Session {
                    proc_state,
                    turn_state,
                    last_activity: Some(SystemTime::now()),
                    ..session(&app.sessions.len().to_string())
                });
            }
        }
        app
    }

    #[test]
    fn attention_button_fits_the_narrowest_window_and_toggles_the_filter() {
        let ctx = context();
        let mut app = crowded(&[
            (12, ProcState::Alive, TurnState::InProgress),
            (34, ProcState::Alive, TurnState::Done),
            (168, ProcState::Dead, TurnState::Done),
            (12, ProcState::Dead, TurnState::InProgress),
        ]);
        let mut nodes = Vec::new();
        // The strip is placed with the width measured in the frame before.
        for _ in 0..3 {
            nodes = header_frame(&ctx, &mut app, 680.0, Vec::new());
        }
        let (button, pressed) = node(&nodes, "12 need attention").unwrap();
        assert!(!pressed);
        assert!(button.right() <= 680.0, "{button:?}");
        assert!(button.width() > 100.0, "full words fit: {button:?}");
        let tabs = node(&nodes, "Overview").unwrap().0;
        let first = node(&nodes, "226").unwrap().0;
        assert!(tabs.right() < first.left(), "{tabs:?} {first:?}");
        assert!(first.right() < button.left(), "{first:?} {button:?}");

        let click = |at: egui::Pos2| {
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            vec![egui::Event::PointerMoved(at), press(true), press(false)]
        };
        app.tab = Tab::Overview;
        header_frame(&ctx, &mut app, 680.0, click(button.center()));
        assert!(app.tab == Tab::Sessions && app.filters.attention_only());
        let nodes = header_frame(&ctx, &mut app, 680.0, Vec::new());
        assert!(node(&nodes, "12 need attention").unwrap().1);
        header_frame(&ctx, &mut app, 680.0, click(button.center()));
        assert!(!app.filters.attention_only());
    }

    #[test]
    fn attention_button_works_from_the_keyboard_and_hides_at_zero() {
        let ctx = context();
        let mut app = crowded(&[(1, ProcState::Dead, TurnState::InProgress)]);
        let key = |key| {
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }]
        };
        header_frame(&ctx, &mut app, 1000.0, Vec::new());
        // Two tabs, then the button.
        for _ in 0..3 {
            header_frame(&ctx, &mut app, 1000.0, key(egui::Key::Tab));
        }
        header_frame(&ctx, &mut app, 1000.0, key(egui::Key::Enter));
        assert!(app.filters.attention_only());
        header_frame(&ctx, &mut app, 1000.0, key(egui::Key::Space));
        assert!(!app.filters.attention_only());
        let nodes = header_frame(&ctx, &mut app, 1000.0, Vec::new());
        assert!(node(&nodes, "1 needs attention").is_some());

        app.scan_error = Some(ScanError::Disconnected);
        let nodes = header_frame(&ctx, &mut app, 1000.0, Vec::new());
        assert!(node(&nodes, "1 needs attention").is_none());
        app.scan_error = None;
        app.sessions.clear();
        let nodes = header_frame(&ctx, &mut app, 1000.0, Vec::new());
        assert!(node(&nodes, "0 need attention").is_none());
    }

    #[test]
    fn a_lasting_read_error_does_not_freeze_the_rows() {
        let mut app = app();
        let ids = |app: &App| {
            let ids = app.sessions.iter().map(|s| s.id.clone());
            ids.collect::<Vec<_>>()
        };
        app.take(snapshot(&["old"], &[]));
        app.take(snapshot(&["new"], &["sessions.json"]));
        assert_eq!(ids(&app), ["old"]);
        app.last_result = Instant::now() - REFRESH * 2;
        app.take(snapshot(&["new"], &["sessions.json"]));
        assert_eq!(ids(&app), ["new"]);
        assert_eq!(app.partial, ["sessions.json"]);
        // Still incomplete: every later scan is shown, not only one per stale period.
        app.take(snapshot(&["newer"], &["sessions.json"]));
        assert_eq!(ids(&app), ["newer"]);
    }

    #[test]
    fn overdue_after_two_poll_intervals() {
        assert!(!stale(REFRESH));
        assert!(stale(REFRESH * 2));
    }
}
