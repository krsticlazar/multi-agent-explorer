use std::fs;
use std::path::Path;

use eframe::egui::{self, RichText, ScrollArea};

use crate::{
    model::{Provider, Session, Status, TaskState, Tokens},
    status::display_status,
};

use super::{
    explorer::{provider_name, token_count},
    status_label, theme,
};

#[derive(Debug, PartialEq, Eq)]
pub struct PlanProgress {
    pub done: usize,
    pub total: usize,
    pub phase: Option<String>,
}

/// Reads `<root>/PLAN.md`. Call from a background thread only.
pub fn read_plan(root: &Path) -> Option<PlanProgress> {
    parse_plan(&fs::read_to_string(root.join("PLAN.md")).ok()?)
}

fn parse_plan(text: &str) -> Option<PlanProgress> {
    let (mut done, mut total) = (0, 0);
    let mut phase = None;
    let mut phase_seen = false;
    let mut status_col: Option<usize> = None;
    for line in text.lines().map(str::trim) {
        if !line.starts_with('|') {
            status_col = None;
            continue;
        }
        let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        if let Some(col) = status_col {
            let Some(cell) = cells.get(col) else { continue };
            if cell.chars().all(|c| matches!(c, '-' | ':' | ' ')) {
                continue;
            }
            total += 1;
            if cell.to_ascii_lowercase().starts_with("done") {
                done += 1;
            } else if !phase_seen {
                // The first not-done step names the phase: "4.2 polish" -> "Phase 4".
                phase = cells[0]
                    .split_once('.')
                    .map(|(n, _)| n)
                    .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
                    .map(|n| format!("Phase {n}"));
                phase_seen = true;
            }
        } else {
            status_col = cells.iter().position(|c| c.eq_ignore_ascii_case("status"));
        }
    }
    (total > 0).then_some(PlanProgress { done, total, phase })
}

const STATUSES: [Status; 11] = [
    Status::Running,
    Status::Idle,
    Status::Completed,
    Status::Waiting,
    Status::Question,
    Status::Blocked,
    Status::Partial,
    Status::RateLimited,
    Status::Failed,
    Status::Interrupted,
    Status::Unknown,
];

/// A quiet card: surface fill, hairline, a weak title and label/value lines.
fn card(ui: &mut egui::Ui, title: &str, lines: &[(&str, String)]) {
    egui::Frame::new()
        .fill(theme::SURFACE)
        .stroke(theme::OUTLINE)
        .corner_radius(8)
        .inner_margin(theme::PANEL)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).weak());
            ui.add_space(f32::from(theme::ROW));
            for (label, value) in lines {
                ui.horizontal(|ui| {
                    ui.label(*label);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(value).monospace());
                    });
                });
            }
        });
}

/// The status mix as one stacked bar, then a legend with every status and its count.
fn status_mix(ui: &mut egui::Ui, statuses: &[Status]) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 8.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 4, theme::SELECTED);
    let mut x = rect.left();
    for status in STATUSES {
        let count = statuses.iter().filter(|s| **s == status).count();
        if count == 0 {
            continue;
        }
        let width = rect.width() * count as f32 / statuses.len() as f32;
        // A 2 pt gap keeps neighbouring segments apart.
        let segment = egui::Rect::from_min_max(
            egui::pos2(x, rect.top()),
            egui::pos2((x + width - 2.0).max(x + 1.0), rect.bottom()),
        );
        painter.rect_filled(segment, 2, theme::status_color(status));
        x += width;
    }
    ui.add_space(f32::from(theme::PANEL));
    let column = (ui.available_width() / 4.0).floor();
    for chunk in STATUSES.chunks(4) {
        ui.horizontal(|ui| {
            for &status in chunk {
                let count = statuses.iter().filter(|s| **s == status).count();
                ui.allocate_ui_with_layout(
                    egui::vec2(column - ui.spacing().item_spacing.x, 24.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_min_width(ui.available_width());
                        status_label(ui, status);
                        let text = RichText::new(count.to_string()).monospace();
                        ui.label(if count == 0 { text.weak() } else { text });
                    },
                );
            }
        });
    }
}

pub(super) fn overview(ui: &mut egui::Ui, sessions: &[Session], plan: Option<&PlanProgress>) {
    ScrollArea::vertical()
        .id_salt("overview_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // set_max_width can widen the ui, so cap at the space a narrow window has.
            ui.set_max_width(ui.available_width().min(960.0));
            ui.horizontal(|ui| {
                ui.label(RichText::new(sessions.len().to_string()).size(32.0));
                ui.label(RichText::new("Total sessions").weak());
            });
            ui.add_space(f32::from(theme::PANEL));
            let statuses: Vec<_> = sessions.iter().map(display_status).collect();
            status_mix(ui, &statuses);
            ui.add_space(theme::SECTION);

            let providers: Vec<_> = [Provider::Claude, Provider::Codex]
                .into_iter()
                .map(|provider| {
                    let count = sessions.iter().filter(|s| s.provider == provider).count();
                    (provider_name(provider), count.to_string())
                })
                .collect();

            let tasks: Vec<_> = sessions.iter().filter(|s| s.task_id.is_some()).collect();
            let task_lines: Vec<_> = [
                ("Completed", Some(TaskState::Completed)),
                ("Partial", Some(TaskState::Partial)),
                ("Blocked", Some(TaskState::Blocked)),
                ("Question", Some(TaskState::Question)),
                ("Failed", Some(TaskState::Failed)),
                ("No report", None),
            ]
            .into_iter()
            .map(|(label, state)| {
                let count = tasks.iter().filter(|s| s.task_state == state).count();
                (label, count.to_string())
            })
            .collect();

            let sum = |field: fn(&Tokens) -> Option<u64>| {
                sessions
                    .iter()
                    .filter_map(|s| field(&s.tokens))
                    .reduce(u64::saturating_add)
            };
            // Cached share uses only sessions where both counts are known.
            let (input, cached) = sessions
                .iter()
                .filter_map(|s| Some((s.tokens.input?, s.tokens.cached_input?)))
                .fold((0u128, 0u128), |(i, c), (a, b)| {
                    (i + u128::from(a), c + u128::from(b))
                });
            let share = (cached * 100 + input / 2)
                .checked_div(input)
                .map_or("n/a".to_owned(), |p| format!("{p}%"));
            let token_lines = [
                ("Input", token_count(sum(|t| t.input))),
                ("Cached share", share),
                ("Output", token_count(sum(|t| t.output))),
                ("Reasoning", token_count(sum(|t| t.reasoning))),
            ];

            ui.columns(3, |columns| {
                card(&mut columns[0], "Providers", &providers);
                if let Some(plan) = plan {
                    // PLAN.md status tables log tasks, not every plan step, so this is shown as
                    // rows marked done rather than as plan progress or a current phase.
                    columns[0].add_space(f32::from(theme::PANEL));
                    card(
                        &mut columns[0],
                        "PLAN.md status table",
                        &[(
                            "Rows marked done",
                            format!("{} / {}", plan.done, plan.total),
                        )],
                    );
                }
                card(&mut columns[1], "Tasks", &task_lines);
                card(&mut columns[2], "Tokens (known values only)", &token_lines);
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plan_progress_and_current_phase() {
        let text = "| Step | Task | Status |\n| --- | --- | --- |\n| 3.1 | T1 | done (5 tests) |\n| 4.1 | T2 | Done |\n| 4.2 polish | T3 | running |\n| 5.1 | T4 | todo |\n";
        assert_eq!(
            parse_plan(text),
            Some(PlanProgress {
                done: 2,
                total: 4,
                phase: Some("Phase 4".into())
            })
        );
        let unnumbered = "| Task | Status |\n| - | - |\n| x | todo |\n";
        assert_eq!(
            parse_plan(unnumbered),
            Some(PlanProgress {
                done: 0,
                total: 1,
                phase: None
            })
        );
        assert_eq!(parse_plan("# No tables here"), None);
        assert_eq!(parse_plan("| a | b |\n| - | - |\n| 1 | 2 |"), None);
    }
}
