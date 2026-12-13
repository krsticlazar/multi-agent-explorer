use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::BTreeSet,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use eframe::egui::{self, Align, Frame, Label, Layout, RichText, ScrollArea};

use crate::{
    model::{Provider, Session, Status, Tokens},
    status::display_status,
};

use super::{ScanError, status_label, theme};

const NA: &str = "n/a";
type Selection = (Provider, String);

#[derive(Default)]
pub(super) struct Filters {
    query: String,
    status: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    role: Option<String>,
}

impl Filters {
    fn matches(&self, session: &Session, status: Status, query: &str) -> bool {
        let matches_filter = |filter: &Option<String>, value: Option<&str>| {
            filter.as_deref().is_none_or(|filter| Some(filter) == value)
        };

        matches_filter(&self.status, Some(status.label()))
            && matches_filter(&self.provider, Some(provider_name(session.provider)))
            && matches_filter(&self.model, session.model.as_deref())
            && matches_filter(&self.role, session.role.as_deref())
            && (query.is_empty()
                || [
                    session.name.as_deref(),
                    Some(session.id.as_str()),
                    session.role.as_deref(),
                    session.model.as_deref(),
                    session.task_id.as_deref(),
                ]
                .into_iter()
                .flatten()
                .any(|value| value.to_lowercase().contains(query)))
    }

    fn show(&mut self, ui: &mut egui::Ui, sessions: &[Session]) {
        ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .hint_text("Search sessions")
                .desired_width(f32::INFINITY),
        );
        ui.columns(4, |columns| {
            filter_combo(
                &mut columns[0],
                "Status",
                &mut self.status,
                sessions
                    .iter()
                    .map(|session| display_status(session).label()),
            );
            filter_combo(
                &mut columns[1],
                "Provider",
                &mut self.provider,
                sessions
                    .iter()
                    .map(|session| provider_name(session.provider)),
            );
            filter_combo(
                &mut columns[2],
                "Model",
                &mut self.model,
                sessions
                    .iter()
                    .filter_map(|session| session.model.as_deref()),
            );
            filter_combo(
                &mut columns[3],
                "Role",
                &mut self.role,
                sessions
                    .iter()
                    .filter_map(|session| session.role.as_deref()),
            );
        });
    }
}

fn filter_combo<'a>(
    ui: &mut egui::Ui,
    label: &str,
    selected: &mut Option<String>,
    values: impl Iterator<Item = &'a str>,
) {
    ui.label(RichText::new(label).small().weak());
    egui::ComboBox::from_id_salt(label)
        .selected_text(selected.as_deref().unwrap_or("All"))
        .width(ui.available_width())
        .truncate()
        .show_ui(ui, |ui| {
            if ui.selectable_label(selected.is_none(), "All").clicked() {
                *selected = None;
            }
            for value in values
                .filter(|value| !value.is_empty())
                .collect::<BTreeSet<_>>()
            {
                if ui
                    .selectable_label(selected.as_deref() == Some(value), value)
                    .clicked()
                {
                    *selected = Some(value.to_owned());
                }
            }
        });
}

pub(super) fn session_list(
    ui: &mut egui::Ui,
    sessions: &[Session],
    root: &Path,
    last_refresh: Option<SystemTime>,
    scan_error: Option<&ScanError>,
    selected: &mut Option<Selection>,
    filters: &mut Filters,
) {
    ui.heading("Sessions");
    ui.add_space(f32::from(theme::ROW));
    filters.show(ui, sessions);
    ui.add_space(f32::from(theme::ROW));
    ScrollArea::vertical()
        .id_salt("sessions_scroll")
        .show(ui, |ui| {
            let message = match (scan_error, last_refresh, sessions.is_empty()) {
                (Some(ScanError::UnreadableFolder), _, _) => Some(("Folder not readable", true)),
                (Some(ScanError::Disconnected), _, _) => Some(("Refresh error", false)),
                (None, None, _) => Some(("Scanning", false)),
                (None, Some(_), true) => Some(("No sessions found", true)),
                (None, Some(_), false) => None,
            };
            if let Some((message, show_path)) = message {
                ui.label(message);
                if show_path {
                    ui.label(RichText::new(root.to_string_lossy()).monospace().weak());
                }
                return;
            }

            let query = filters.query.trim().to_lowercase();
            let mut rows: Vec<_> = sessions
                .iter()
                .map(|session| (session, display_status(session)))
                .filter(|(session, status)| filters.matches(session, *status, &query))
                .map(|(session, status)| (session, status, display_name(session)))
                .collect();
            if rows.is_empty() {
                ui.label("No matching sessions");
                if ui.button("Clear filters").clicked() {
                    *filters = Filters::default();
                }
                return;
            }

            rows.sort_by(|(left, _, left_name), (right, _, right_name)| {
                (Reverse(left.last_activity), left_name, &left.id).cmp(&(
                    Reverse(right.last_activity),
                    right_name,
                    &right.id,
                ))
            });
            let today = utc_seconds(SystemTime::now()).div_euclid(86_400);
            for provider in [Provider::Claude, Provider::Codex] {
                let mut group = rows
                    .iter()
                    .filter(|(session, _, _)| session.provider == provider)
                    .peekable();
                if group.peek().is_none() {
                    continue;
                }
                ui.heading(provider_name(provider));
                for (session, status, name) in group {
                    if session_row(
                        ui,
                        session,
                        *status,
                        name,
                        today,
                        is_selected(selected.as_ref(), session),
                    ) {
                        *selected = Some((provider, session.id.clone()));
                    }
                }
                ui.add_space(theme::SECTION);
            }
        });
}

fn session_row(
    ui: &mut egui::Ui,
    session: &Session,
    status: Status,
    name: &str,
    today: i128,
    selected: bool,
) -> bool {
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), 44.0));
    let id = ui.make_persistent_id((provider_name(session.provider), &session.id));
    let response = ui.interact(rect, id, egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, name)
    });
    let fill = if selected {
        theme::SELECTED
    } else if response.hovered() {
        theme::HOVER
    } else {
        theme::BACKGROUND
    };
    let painter = ui.painter();
    painter.rect_filled(rect, theme::RADIUS, fill);
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            theme::RADIUS,
            egui::Stroke::new(1.0, theme::TEXT_PRIMARY),
            egui::StrokeKind::Inside,
        );
    }
    let accent = match session.provider {
        Provider::Claude => theme::CLAUDE,
        Provider::Codex => theme::CODEX,
    };
    painter.rect_filled(
        egui::Rect::from_min_size(rect.min, egui::vec2(2.0, rect.height())),
        theme::RADIUS,
        accent,
    );

    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect.shrink2(egui::vec2(f32::from(theme::ROW), theme::INLINE))),
    );
    row.spacing_mut().item_spacing.y = 0.0;
    row.style_mut().interaction.selectable_labels = false;
    row.allocate_ui_with_layout(
        egui::vec2(row.available_width(), row.spacing().interact_size.y),
        Layout::right_to_left(Align::Center),
        |ui| {
            status_chip(ui, status);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(Label::new(name).truncate());
            });
        },
    );
    let activity = formatted_time(session.last_activity, Some(today));
    let metadata = format!(
        "{} · {} · {activity}",
        session.role.as_deref().unwrap_or(NA),
        session.model.as_deref().unwrap_or(NA),
    );
    row.add(Label::new(RichText::new(metadata).small().weak()).truncate());
    // Re-register after the child labels so the row stays the topmost click target.
    ui.interact(rect, id, egui::Sense::click()).clicked()
}

pub(super) fn session_details(
    ui: &mut egui::Ui,
    sessions: &[Session],
    selected: Option<&Selection>,
) {
    ui.heading("Session details");
    ui.add_space(f32::from(theme::ROW));
    ScrollArea::vertical()
        .id_salt("details_scroll")
        .show(ui, |ui| {
            let Some(session) = sessions
                .iter()
                .find(|session| is_selected(selected, session))
            else {
                ui.label(RichText::new("Select a session to view details").weak());
                return;
            };
            ui.push_id((provider_name(session.provider), &session.id), |ui| {
                show_details(ui, session);
            });
        });
}

fn show_details(ui: &mut egui::Ui, session: &Session) {
    let provider = provider_name(session.provider);
    let id = present(Some(&session.id));
    for (label, value) in [
        ("Session name", session.name.as_deref()),
        ("Role", session.role.as_deref()),
        ("Provider", Some(provider)),
        ("Model", session.model.as_deref()),
        ("Reasoning effort", session.effort.as_deref()),
    ] {
        field(ui, label, value);
    }
    let id_label = match session.provider {
        Provider::Claude => "Session ID",
        Provider::Codex => "Thread ID",
    };
    detail_row(ui, id_label, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            if let Some(id) = id {
                copy_button(ui, "Copy ID", id);
            }
            ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                ui.add(Label::new(RichText::new(id.unwrap_or(NA)).monospace()).wrap());
            });
        });
    });
    detail_row(ui, "Status", |ui| status_chip(ui, display_status(session)));
    detail_row(ui, "Working directory", |ui| {
        ui.add(
            Label::new(RichText::new(present(session.cwd.as_deref()).unwrap_or(NA)).monospace())
                .wrap(),
        );
    });
    field(ui, "Current task", session.task_id.as_deref());
    field(ui, "Start time", Some(&formatted_time(session.start, None)));
    field(
        ui,
        "Last activity",
        Some(&formatted_time(session.last_activity, None)),
    );
    field(
        ui,
        "Duration",
        Some(&formatted_duration(session.start, session.last_activity)),
    );

    ui.add_space(f32::from(theme::ROW));
    ui.heading("Token usage");
    field(ui, "Input", Some(&input_tokens(&session.tokens)));
    field(ui, "Output", Some(&token_count(session.tokens.output)));
    field(
        ui,
        "Reasoning",
        Some(&token_count(session.tokens.reasoning)),
    );

    ui.add_space(f32::from(theme::ROW));
    detail_row(ui, "Parent session", |ui| {
        ui.add(
            Label::new(
                RichText::new(present(session.parent_id.as_deref()).unwrap_or(NA)).monospace(),
            )
            .wrap(),
        );
    });
    field(ui, "Git branch / worktree", session.git_branch.as_deref());

    if session.provider == Provider::Claude
        && session.parent_id.is_none()
        && let Some(id) = id
    {
        ui.add_space(theme::SECTION);
        let command = format!("claude --resume {id}");
        ui.horizontal_wrapped(|ui| {
            ui.add(Label::new(RichText::new(&command).monospace()).wrap());
            copy_button(ui, "Copy command", &command);
        });
    }
}

fn detail_row(ui: &mut egui::Ui, label: &str, show_value: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui(egui::vec2(132.0, 0.0), |ui| {
            ui.label(RichText::new(label).weak());
        });
        show_value(ui);
    });
}

fn field(ui: &mut egui::Ui, label: &str, value: Option<&str>) {
    detail_row(ui, label, |ui| {
        ui.add(Label::new(present(value).unwrap_or(NA)).wrap());
    });
}

fn status_chip(ui: &mut egui::Ui, status: Status) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let label_width = ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(status.label().to_owned(), font, theme::status_color(status))
            .size()
            .x
    });
    let content_width = 6.0 + ui.spacing().item_spacing.x + label_width;
    Frame::new()
        .stroke(theme::OUTLINE)
        .corner_radius(theme::RADIUS)
        .inner_margin(egui::Margin::symmetric(theme::ROW, 0))
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(content_width, ui.spacing().interact_size.y),
                Layout::left_to_right(Align::Center),
                |ui| status_label(ui, status),
            );
        });
}

fn copy_button(ui: &mut egui::Ui, label: &str, value: &str) {
    let id = ui.make_persistent_id(label);
    let now = ui.input(|input| input.time);
    let copied = ui
        .ctx()
        .data(|data| data.get_temp::<f64>(id))
        .is_some_and(|until| now < until);
    let button = ui.button(if copied { "Copied" } else { label });
    if button.clicked() {
        ui.ctx().copy_text(value.to_owned());
        ui.ctx().data_mut(|data| data.insert_temp(id, now + 1.5));
        ui.ctx().request_repaint_after(Duration::from_millis(1500));
    }
}

fn provider_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude Code",
        Provider::Codex => "Codex",
    }
}

fn is_selected(selected: Option<&Selection>, session: &Session) -> bool {
    selected.is_some_and(|(provider, id)| *provider == session.provider && *id == session.id)
}

fn present(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.trim().is_empty())
}

fn display_name(session: &Session) -> Cow<'_, str> {
    if let Some(name) = present(session.name.as_deref()) {
        return name.into();
    }
    if let Some(role) = present(session.role.as_deref()) {
        if session.provider == Provider::Codex
            && let Some(task) = present(session.task_id.as_deref())
        {
            return format!("{task} {role}").into();
        }
        return role.into();
    }
    let end = session
        .id
        .char_indices()
        .nth(8)
        .map_or(session.id.len(), |(end, _)| end);
    session.id[..end].into()
}

fn token_count(value: Option<u64>) -> String {
    let Some(value) = value else {
        return NA.to_owned();
    };
    let digits = value.to_string();
    let mut count = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            count.push(',');
        }
        count.push(digit);
    }
    count
}

fn input_tokens(tokens: &Tokens) -> String {
    let share = match (tokens.input, tokens.cached_input) {
        (Some(input), Some(cached)) if input > 0 => {
            let input = u128::from(input);
            let percentage = (u128::from(cached) * 100 + input / 2) / input;
            format!("{percentage}%")
        }
        _ => NA.to_owned(),
    };
    format!(
        "{} ({} cached · {share})",
        token_count(tokens.input),
        token_count(tokens.cached_input),
    )
}

fn formatted_duration(start: Option<SystemTime>, last_activity: Option<SystemTime>) -> String {
    let (Some(start), Some(last_activity)) = (start, last_activity) else {
        return NA.to_owned();
    };
    let Ok(duration) = last_activity.duration_since(start) else {
        return NA.to_owned();
    };
    let seconds = duration.as_secs();
    if seconds >= 3600 {
        format!("{}h {:02}m", seconds / 3600, seconds / 60 % 60)
    } else {
        format!("{:02}m {:02}s", seconds / 60, seconds % 60)
    }
}

fn utc_seconds(time: SystemTime) -> i128 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i128::from(duration.as_secs()),
        Err(error) => {
            let duration = error.duration();
            -i128::from(duration.as_secs()) - i128::from(duration.subsec_nanos() > 0)
        }
    }
}

fn formatted_time(time: Option<SystemTime>, today: Option<i128>) -> String {
    let Some(time) = time else {
        return NA.to_owned();
    };
    let seconds = utc_seconds(time);
    let day = seconds.div_euclid(86_400);
    let clock = seconds.rem_euclid(86_400);
    let clock = format!(
        "{:02}:{:02}:{:02} UTC",
        clock / 3600,
        clock / 60 % 60,
        clock % 60
    );
    if today == Some(day) {
        return clock;
    }

    // Shift to a March-based Gregorian calendar so the leap day ends the year.
    let days = day + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let march_month = (5 * day_of_year + 2) / 153;
    let date = day_of_year - (153 * march_month + 2) / 5 + 1;
    let month = (march_month + 2) % 12 + 1;
    let year = era * 400 + year_of_era + i128::from(month <= 2);
    format!("{year:04}-{month:02}-{date:02} {clock}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session {
            provider: Provider::Codex,
            id: "12345678-1234-1234-1234-123456789012".into(),
            name: Some("Release Review".into()),
            role: Some("Backend".into()),
            model: Some("gpt-6.2-sol".into()),
            effort: None,
            cwd: None,
            git_branch: None,
            parent_id: None,
            task_id: Some("TASK-016".into()),
            start: None,
            last_activity: None,
            tokens: Tokens::default(),
            proc_state: Default::default(),
            turn_state: Default::default(),
            task_state: None,
        }
    }

    #[test]
    fn falls_back_to_worker_task_role_or_short_id() {
        let mut session = session();
        assert_eq!(display_name(&session), "Release Review");
        session.name = Some(" ".into());
        assert_eq!(display_name(&session), "TASK-016 Backend");
        session.task_id = None;
        assert_eq!(display_name(&session), "Backend");
        session.role = None;
        assert_eq!(display_name(&session), "12345678");
        session.id = "αβγδεζηθικ".into();
        assert_eq!(display_name(&session), "αβγδεζηθ");
    }

    #[test]
    fn searches_all_fields_and_applies_filters_together() {
        let mut filters = Filters {
            status: Some("Unknown".into()),
            provider: Some("Codex".into()),
            model: Some("gpt-6.2-sol".into()),
            role: Some("Backend".into()),
            ..Default::default()
        };
        let mut session = session();
        let status = display_status(&session);
        for query in ["LEASE RE", "5678-1234", "BACK", "6.2-SOL", "TASK-01", ""] {
            assert!(filters.matches(&session, status, &query.to_lowercase()));
        }
        assert!(!filters.matches(&session, status, "missing"));
        assert!(!filters.matches(&session, Status::Running, "back"));
        filters.model = Some("another model".into());
        assert!(!filters.matches(&session, status, "back"));
        filters.model = None;
        session.provider = Provider::Claude;
        assert!(!filters.matches(&session, status, "back"));
        filters.provider = None;
        session.role = None;
        assert!(!filters.matches(&session, status, "release"));
        assert!(Filters::default().matches(&session, status, ""));
    }

    #[test]
    fn formats_tokens_and_cached_share() {
        let mut tokens = Tokens {
            input: Some(20_000),
            cached_input: Some(5_000),
            ..Default::default()
        };
        assert_eq!(input_tokens(&tokens), "20,000 (5,000 cached · 25%)");
        tokens.cached_input = None;
        assert_eq!(input_tokens(&tokens), "20,000 (n/a cached · n/a)");
        tokens.cached_input = Some(0);
        assert_eq!(input_tokens(&tokens), "20,000 (0 cached · 0%)");
        tokens.input = Some(0);
        assert_eq!(input_tokens(&tokens), "0 (0 cached · n/a)");
        tokens.input = None;
        assert_eq!(input_tokens(&tokens), "n/a (0 cached · n/a)");
        assert_eq!(token_count(None), "n/a");
        assert_eq!(token_count(Some(u64::MAX)), "18,446,744,073,709,551,615");
    }

    #[test]
    fn formats_elapsed_time() {
        let start = Some(UNIX_EPOCH);
        let activity = |seconds| Some(UNIX_EPOCH + Duration::from_secs(seconds));
        assert_eq!(formatted_duration(start, activity(522)), "08m 42s");
        assert_eq!(formatted_duration(start, activity(4080)), "1h 08m");
        assert_eq!(formatted_duration(start, start), "00m 00s");
        assert_eq!(formatted_duration(None, start), "n/a");
        assert_eq!(formatted_duration(activity(1), start), "n/a");
    }

    #[test]
    fn shows_utc_dates_for_earlier_activity_and_details() {
        let leap_day = UNIX_EPOCH + Duration::from_secs(1_709_164_800);
        assert_eq!(
            formatted_time(Some(leap_day), None),
            "2024-02-29 00:00:00 UTC"
        );
        let today = utc_seconds(leap_day).div_euclid(86_400);
        assert_eq!(formatted_time(Some(leap_day), Some(today)), "00:00:00 UTC");
        assert_eq!(
            formatted_time(Some(UNIX_EPOCH - Duration::from_millis(1)), Some(0)),
            "1969-12-31 23:59:59 UTC"
        );
    }
}
