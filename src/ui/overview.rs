use std::fs;
use std::path::Path;

use eframe::egui::{self, RichText, ScrollArea};

use crate::{
    model::{Provider, Session, Status, TaskState, Tokens},
    status::display_status,
};

use super::{
    explorer::{provider_name, token_count},
    fonts, icons, theme, widgets,
};

#[derive(Debug, PartialEq, Eq)]
pub struct PlanProgress {
    pub done: usize,
    pub total: usize,
}

/// Reads `<root>/PLAN.md`. Call from a background thread only.
pub fn read_plan(root: &Path) -> Option<PlanProgress> {
    parse_plan(&fs::read_to_string(root.join("PLAN.md")).ok()?)
}

fn parse_plan(text: &str) -> Option<PlanProgress> {
    let (mut done, mut total) = (0, 0);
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
            }
        } else {
            status_col = cells.iter().position(|c| c.eq_ignore_ascii_case("status"));
        }
    }
    (total > 0).then_some(PlanProgress { done, total })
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

/// A glass card: icon heading, then label/value lines at a comfortable 28 pt height.
fn card(ui: &mut egui::Ui, icon: &str, title: &str, lines: &[(&str, String)]) {
    widgets::glass(ui, theme::M4, |ui| {
        ui.set_width(ui.available_width());
        widgets::section_heading(ui, Some(icon), title);
        for (label, value) in lines {
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 28.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.label(RichText::new(*label).color(theme::TEXT_SECONDARY));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(value).monospace().color(theme::TEXT_PRIMARY));
                    });
                },
            );
        }
    });
}

/// The hero: total, the status mix as one stacked bar, then a legend of every status with its count.
fn hero(ui: &mut egui::Ui, total: usize, statuses: &[Status]) {
    widgets::glass(ui, theme::M4, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(total.to_string())
                    .font(fonts::semibold(theme::DISPLAY))
                    .color(theme::TEXT_PRIMARY),
            );
            ui.label(RichText::new("Total sessions").color(theme::TEXT_SECONDARY));
        });
        ui.add_space(theme::S3);
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 10.0), egui::Sense::hover());
        let counts: Vec<usize> = STATUSES
            .iter()
            .map(|status| statuses.iter().filter(|s| *s == status).count())
            .collect();
        let segments: Vec<_> = STATUSES
            .iter()
            .zip(&counts)
            .map(|(&status, &count)| {
                (
                    count as f32 / total.max(1) as f32,
                    theme::status_color(status),
                )
            })
            .collect();
        widgets::paint_bar(ui.painter(), rect, &segments);
        ui.add_space(theme::S3);
        let columns = if ui.available_width() < 560.0 { 2 } else { 4 };
        let cell = (ui.available_width() / columns as f32).floor();
        for (statuses, counts) in STATUSES.chunks(columns).zip(counts.chunks(columns)) {
            ui.horizontal_top(|ui| {
                for (&status, &count) in statuses.iter().zip(counts) {
                    ui.allocate_ui_with_layout(
                        egui::vec2(cell - ui.spacing().item_spacing.x, 24.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_width(ui.available_width());
                            // Keep the cell as tall as the others: the default row is 30 pt.
                            ui.spacing_mut().interact_size.y = 24.0;
                            widgets::status_text(ui, status);
                            let color = if count == 0 {
                                theme::TEXT_TERTIARY
                            } else {
                                theme::TEXT_PRIMARY
                            };
                            ui.label(RichText::new(count.to_string()).monospace().color(color));
                        },
                    );
                }
            });
        }
    });
}

pub(super) fn overview(ui: &mut egui::Ui, sessions: &[Session], plan: Option<&PlanProgress>) {
    ScrollArea::vertical()
        .id_salt("overview_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // set_max_width can widen the ui, so cap at the space a narrow window has.
            ui.set_max_width(ui.available_width().min(960.0));
            let statuses: Vec<_> = sessions.iter().map(display_status).collect();
            hero(ui, sessions.len(), &statuses);
            ui.add_space(theme::S6);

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

            // PLAN.md status tables log tasks, not every plan step, so this is shown as
            // rows marked done rather than as plan progress or a current phase.
            let plan_line = plan.map(|plan| {
                [(
                    "Rows marked done",
                    format!("{} / {}", plan.done, plan.total),
                )]
            });
            let providers_card = |ui: &mut egui::Ui| {
                card(ui, icons::USERS, "Providers", &providers);
                if let Some(line) = &plan_line {
                    ui.add_space(theme::S4);
                    card(ui, icons::FILE_TEXT, "PLAN.md status table", line);
                }
            };
            let tasks_card = |ui: &mut egui::Ui| card(ui, icons::LIST_CHECKS, "Tasks", &task_lines);
            let tokens_card = |ui: &mut egui::Ui| {
                card(ui, icons::COINS, "Tokens (known values only)", &token_lines)
            };
            if ui.available_width() < 720.0 {
                providers_card(ui);
                ui.add_space(theme::S4);
                tasks_card(ui);
                ui.add_space(theme::S4);
                tokens_card(ui);
            } else {
                ui.spacing_mut().item_spacing.x = theme::S4;
                ui.columns(3, |columns| {
                    providers_card(&mut columns[0]);
                    tasks_card(&mut columns[1]);
                    tokens_card(&mut columns[2]);
                });
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_status_rows_independently_of_step_numbers() {
        let text = "| Step | Task | Status |\n| --- | --- | --- |\n| 3.1 | T1 | done (5 tests) |\n| 4.1 | T2 | Done |\n| 4.2 polish | T3 | running |\n| 5.1 | T4 | todo |\n";
        assert_eq!(parse_plan(text), Some(PlanProgress { done: 2, total: 4 }));
        assert_eq!(parse_plan(text), parse_plan(&text.replace("4.2", "99.5")));
        let unnumbered = "| Task | Status |\n| - | - |\n| x | todo |\n";
        assert_eq!(
            parse_plan(unnumbered),
            Some(PlanProgress { done: 0, total: 1 })
        );
        assert_eq!(parse_plan("# No tables here"), None);
        assert_eq!(parse_plan("| a | b |\n| - | - |\n| 1 | 2 |"), None);
    }
}
