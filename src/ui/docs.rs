//! The pages behind the menu bar: short built-in texts about MAX, all in one modal.

use eframe::egui::{self, Align, Layout, RichText};

use super::{explorer, icons, theme, widgets};
use crate::model::Status;

const MASKL: &str = "https://github.com/krsticlazar/multi-agent-session-kleaner/releases";
const REPOSITORY: &str = "https://github.com/krsticlazar/multi-agent-explorer";
const ISSUES: &str = "https://github.com/krsticlazar/multi-agent-explorer/issues";

const HOW: &[(&str, &str)] = &[
    (
        "Workspaces",
        "Open a project folder to see its Claude Code and Codex sessions. The view refreshes every 5 seconds.",
    ),
    (
        "Sessions",
        "Newest first, with subagents under the session that started them. Click a session for its details.",
    ),
    (
        "Filters",
        "Search, or filter by status, provider, model and role.",
    ),
    (
        "Attention",
        "The header counts sessions from the last 24 hours that need a look. Click the count to list only those.",
    ),
    (
        "Overview",
        "Status mix, token totals and progress from the project's PLAN.md.",
    ),
    (
        "Codex runs",
        "Codex does not record which Claude Code session started a run. The README on GitHub shows the label that links them.",
    ),
    #[cfg(target_os = "linux")]
    (
        "Linux updates",
        "MAX checks Linux releases at startup. Update & restart verifies the download and replaces the binary in one step. Other MAX windows stay open on the old version. If the new version fails to start, MAX restores the old binary.",
    ),
];

const STATUSES: &[(Status, &str)] = &[
    (
        Status::Running,
        "The process is alive and working on a turn.",
    ),
    (
        Status::Waiting,
        "Claude Code reports that the session is waiting for you.",
    ),
    (
        Status::Idle,
        "The process is alive and its last turn is done.",
    ),
    (
        Status::Completed,
        "The last turn is done and the agent has ended.",
    ),
    (
        Status::Interrupted,
        "The turn was aborted, or the process ended mid-turn.",
    ),
    (
        Status::RateLimited,
        "The last turn ended with a usage or rate limit error.",
    ),
    (
        Status::Failed,
        "The last turn failed, for example with an API error.",
    ),
    (Status::Question, "The worker's report asks a question."),
    (
        Status::Blocked,
        "The worker's report says it cannot continue.",
    ),
    (
        Status::Partial,
        "The worker's report says only a part is done.",
    ),
    (Status::Unknown, "There is no reliable signal."),
];

const SHORTCUTS: &[(&str, &str)] = &[
    ("F5", "Refresh the open workspace"),
    ("Ctrl+Shift+N", "New window"),
    ("Tab, Shift+Tab", "Next or previous control"),
    ("Enter or Space", "Use the focused control"),
    (
        "Left, Right",
        "Close or open the focused group of subagents",
    ),
    ("Esc", "Close a menu or a dialog"),
    ("Ctrl and +, - or 0", "Zoom in, zoom out or reset"),
];

const PRIVACY: &[(&str, &str)] = &[
    (
        "Reads",
        "~/.claude, ~/.codex, the project's .runtime folder and PLAN.md, its Git worktree list, and the list of running processes.",
    ),
    ("Never reads", "Credential files and .env files."),
    (
        "Writes",
        "Its own workspace list and, when you approve an update, its own executable. Never your project, ~/.claude or ~/.codex.",
    ),
    (
        "Agents",
        "MAX never starts, stops, resumes or messages an agent.",
    ),
    (
        "Network",
        "MAX checks GitHub for updates at startup. An update downloads only after you approve it, and links open only when you click them.",
    ),
    (
        "Your data",
        "Nothing about your sessions, projects or files leaves your computer. No telemetry, no account.",
    ),
];

const LICENSES: &[(&str, &str)] = &[
    ("MAX", include_str!("../../LICENSE")),
    (
        "Inter font",
        include_str!("../../assets/fonts/OFL-Inter.txt"),
    ),
    (
        "JetBrains Mono font",
        include_str!("../../assets/fonts/OFL-JetBrainsMono.txt"),
    ),
    (
        "Lucide icons",
        include_str!("../../assets/fonts/LICENSE-lucide.txt"),
    ),
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    How,
    Statuses,
    Shortcuts,
    Privacy,
    Licenses,
    About,
    Delete,
}

impl Page {
    const GUIDES: [Self; 5] = [
        Self::How,
        Self::Statuses,
        Self::Shortcuts,
        Self::Privacy,
        Self::Licenses,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::How => "How MAX works",
            Self::Statuses => "Session statuses",
            Self::Shortcuts => "Keyboard shortcuts",
            Self::Privacy => "Privacy and permissions",
            Self::Licenses => "Licenses",
            Self::About => "About MAX",
            Self::Delete => "Want to delete sessions?",
        }
    }

    fn body(self, ui: &mut egui::Ui) {
        match self {
            Self::How => rows(ui, HOW),
            Self::Statuses => {
                for (status, meaning) in STATUSES {
                    widgets::property_row(ui, status.label(), |ui| {
                        widgets::lamp(ui, theme::status_color(*status));
                        text(ui, meaning);
                    });
                }
            }
            Self::Shortcuts => rows(ui, SHORTCUTS),
            Self::Privacy => rows(ui, PRIVACY),
            Self::Licenses => {
                for (name, license) in LICENSES {
                    widgets::section_heading(ui, None, name);
                    ui.label(RichText::new(*license).small().color(theme::TEXT_SECONDARY));
                    ui.add_space(theme::S4);
                }
                text(
                    ui,
                    "The Rust libraries MAX uses are listed in Cargo.toml on GitHub.",
                );
            }
            Self::About => {
                text(
                    ui,
                    "See every Claude Code and Codex session in a project folder: what is running, what is done, and which agent started which.",
                );
                rows(
                    ui,
                    &[("Version", env!("CARGO_PKG_VERSION")), ("License", "MIT")],
                );
            }
            Self::Delete => text(
                ui,
                "MAX only reads. To archive or permanently delete Codex and Claude Code sessions, try MASKL.",
            ),
        }
    }

    /// The page's link button: label and address. Opened only on click.
    fn link(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::About => Some(("View on GitHub", REPOSITORY)),
            Self::Delete => Some(("Get MASKL", MASKL)),
            _ => None,
        }
    }
}

fn text(ui: &mut egui::Ui, value: &str) {
    ui.label(RichText::new(value).color(theme::TEXT_SECONDARY));
}

fn rows(ui: &mut egui::Ui, rows: &[(&str, &str)]) {
    for (label, value) in rows {
        widgets::property_row(ui, label, |ui| text(ui, value));
    }
}

/// The entries of the Documentation menu.
pub fn menu(ui: &mut egui::Ui, open: &mut Option<Page>) {
    for page in Page::GUIDES {
        if ui.button(page.title()).clicked() {
            *open = Some(page);
            // Only a mouse click closes a menu by itself.
            ui.close();
        }
    }
    ui.separator();
    if ui.button("Report a problem...").clicked() {
        explorer::open_url(ISSUES);
        ui.close();
    }
    if ui.button(Page::About.title()).clicked() {
        *open = Some(Page::About);
        ui.close();
    }
}

/// Shows the open page; Close, Esc and a click outside set it to `None`.
pub fn dialog(ctx: &egui::Context, open: &mut Option<Page>) {
    let Some(page) = *open else {
        return;
    };
    let mut close = false;
    let out = egui::Modal::new(egui::Id::unique("docs-dialog"))
        .frame(widgets::dialog_frame())
        .show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 80.0).min(520.0));
            ui.spacing_mut().item_spacing.y = theme::S2;
            let icon = match page {
                Page::Delete => icons::TRASH,
                Page::Privacy => icons::SHIELD,
                _ => icons::FILE_TEXT,
            };
            widgets::dialog_title(ui, icon, theme::ACCENT, page.title());
            ui.add_space(theme::S2);
            // Room for the title, the buttons and the margins, so Close stays in the window.
            let height = (ctx.content_rect().height() - 190.0).max(60.0);
            ui.spacing_mut().scroll.dormant_handle_opacity = 0.35;
            egui::ScrollArea::vertical()
                .id_salt(page.title())
                .auto_shrink([false, true])
                .max_height(height)
                .show(ui, |ui| page.body(ui));
            ui.add_space(theme::S3);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some((label, url)) = page.link()
                        && widgets::primary_button(ui, Some(icons::EXTERNAL_LINK), label).clicked()
                    {
                        explorer::open_url(url);
                    }
                    close = widgets::button(ui, None, "Close").clicked();
                });
            });
        });
    if close || out.should_close() {
        *open = None;
    }
}
