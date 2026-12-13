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

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(theme::SECTION);
    ui.label(RichText::new(title).strong());
    ui.add_space(theme::INLINE);
}

fn line(ui: &mut egui::Ui, label: &str, value: impl Into<String>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).weak());
        ui.label(RichText::new(value.into()).strong());
    });
}

pub(super) fn overview(ui: &mut egui::Ui, sessions: &[Session], plan: Option<&PlanProgress>) {
    ui.heading("Overview");
    ScrollArea::vertical()
        .id_salt("overview_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            line(ui, "Total sessions", sessions.len().to_string());

            section(ui, "Status");
            let statuses: Vec<_> = sessions.iter().map(display_status).collect();
            for status in [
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
            ] {
                ui.horizontal(|ui| {
                    status_label(ui, status);
                    let count = statuses.iter().filter(|s| **s == status).count();
                    ui.label(RichText::new(count.to_string()).strong());
                });
            }

            section(ui, "Providers");
            for provider in [Provider::Claude, Provider::Codex] {
                let count = sessions.iter().filter(|s| s.provider == provider).count();
                line(ui, provider_name(provider), count.to_string());
            }

            section(ui, "Tasks");
            let tasks: Vec<_> = sessions.iter().filter(|s| s.task_id.is_some()).collect();
            for (label, state) in [
                ("Completed", Some(TaskState::Completed)),
                ("Partial", Some(TaskState::Partial)),
                ("Blocked", Some(TaskState::Blocked)),
                ("Question", Some(TaskState::Question)),
                ("Failed", Some(TaskState::Failed)),
                ("No report", None),
            ] {
                let count = tasks.iter().filter(|s| s.task_state == state).count();
                line(ui, label, count.to_string());
            }

            section(ui, "Tokens (known values only)");
            let sum = |field: fn(&Tokens) -> Option<u64>| {
                sessions
                    .iter()
                    .filter_map(|s| field(&s.tokens))
                    .reduce(u64::saturating_add)
            };
            let totals = Tokens {
                input: sum(|t| t.input),
                cached_input: None,
                output: sum(|t| t.output),
                reasoning: sum(|t| t.reasoning),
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
            line(ui, "Input", token_count(totals.input));
            line(ui, "Cached share", share);
            line(ui, "Output", token_count(totals.output));
            line(ui, "Reasoning", token_count(totals.reasoning));

            if let Some(plan) = plan {
                section(ui, "Plan");
                let percent = plan.done * 100 / plan.total;
                line(
                    ui,
                    "Progress",
                    format!("{} / {} done ({percent}%)", plan.done, plan.total),
                );
                if let Some(phase) = &plan.phase {
                    line(ui, "Current phase", phase.as_str());
                }
            }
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
