use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::{BTreeSet, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use eframe::egui::{self, Align, Label, Layout, Margin, RichText, ScrollArea};

use crate::{
    localtime::{self, formatted_time},
    model::{Provider, Session, Status, Tokens, TurnState},
    status::display_status,
};

use super::{ScanError, fonts, icons, motion, theme, tree, widgets};

const NA: &str = "n/a";
type Selection = (Provider, String);

/// Whether the session waits for the user: a status that needs a look, active in the last 24 hours.
pub(super) fn needs_attention(session: &Session, now: SystemTime) -> bool {
    const RECENT: Duration = Duration::from_secs(24 * 60 * 60);
    // A lead stops its workers on purpose, so nobody has to act.
    if session.provider == Provider::Claude
        && session.parent_id.is_some()
        && session.turn_state == TurnState::Interrupted
    {
        return false;
    }
    matches!(
        display_status(session),
        Status::Waiting
            | Status::Question
            | Status::Blocked
            | Status::Partial
            | Status::RateLimited
            | Status::Failed
            | Status::Interrupted
    ) && session.last_activity.is_some_and(|at| {
        // A time ahead of the clock is as recent as it gets.
        now.duration_since(at).map_or(true, |age| age <= RECENT)
    })
}

pub(super) fn attention_words(count: usize) -> String {
    format!(
        "{count} need{} attention",
        if count == 1 { "s" } else { "" }
    )
}

#[derive(Default, Clone, PartialEq)]
pub(super) struct Filters {
    query: String,
    status: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    role: Option<String>,
    attention: bool,
}

impl Filters {
    fn is_active(&self) -> bool {
        !self.query.is_empty()
            || self.status.is_some()
            || self.provider.is_some()
            || self.model.is_some()
            || self.role.is_some()
            || self.attention
    }

    fn matches(&self, session: &Session, status: Status, query: &str) -> bool {
        let matches_filter = |filter: &Option<String>, value: Option<&str>| {
            filter.as_deref().is_none_or(|filter| Some(filter) == value)
        };

        matches_filter(&self.status, Some(status.label()))
            && matches_filter(&self.provider, Some(provider_name(session.provider)))
            && matches_filter(&self.model, session.model.as_deref())
            && matches_filter(&self.role, session.role.as_deref())
            && (!self.attention || needs_attention(session, SystemTime::now()))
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
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = theme::S2;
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
        });
        if self.is_active() {
            ui.add_space(theme::S2);
            if widgets::ghost_button(ui, Some(icons::FILTER_X), "Clear filters").clicked() {
                *self = Self::default();
            }
        }
    }
}

fn filter_combo<'a>(
    ui: &mut egui::Ui,
    label: &str,
    selected: &mut Option<String>,
    values: impl Iterator<Item = &'a str>,
) {
    // The filter name stands in for "All", so the row needs no caption line.
    ui.scope(|ui| {
        if selected.is_some() {
            widgets::tint_active(ui);
        }
        let combo = egui::ComboBox::from_id_salt(label)
            .selected_text(match selected.as_deref() {
                Some(value) => RichText::new(value).color(theme::TEXT_PRIMARY),
                None => RichText::new(label).color(theme::TEXT_SECONDARY),
            })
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
        if combo.response.has_focus() {
            widgets::focus_ring(ui.painter(), combo.response.rect, theme::R_MD);
        }
    });
}

/// One shown list row: a session, its tree depth and its group facts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Row {
    index: usize,
    depth: usize,
    /// Session index of the row's tree parent, if any.
    parent: Option<usize>,
    /// Every session below this one in the tree, shown or hidden.
    descendants: usize,
    /// Running sessions among `descendants`.
    running: usize,
    /// Sessions among `descendants` that need attention.
    attention: usize,
    /// The group is open; always false for a row without descendants.
    expanded: bool,
}

/// Which groups are open. Memory only; groups not toggled since the last "all" follow `expand_all`.
#[derive(Default)]
struct Groups {
    expand_all: bool,
    toggled: HashSet<egui::Id>,
}

impl Groups {
    fn is_expanded(&self, id: egui::Id) -> bool {
        self.expand_all != self.toggled.contains(&id)
    }

    fn toggle(&mut self, id: egui::Id) {
        if !self.toggled.remove(&id) {
            self.toggled.insert(id);
        }
    }

    fn set_all(&mut self, expanded: bool) {
        self.expand_all = expanded;
        self.toggled.clear();
    }
}

fn group_id(session: &Session) -> egui::Id {
    egui::Id::unique((provider_name(session.provider), session.row_key()))
}

#[derive(Default)]
pub(super) struct List {
    filters: Filters,
    cached: Option<(Filters, Vec<(usize, usize)>)>,
    groups: Groups,
    shown: Option<Vec<Row>>,
}

impl List {
    pub(super) fn invalidate(&mut self) {
        self.cached = None;
        self.shown = None;
    }

    pub(super) fn attention_only(&self) -> bool {
        self.filters.attention
    }

    /// Clears the search and the other filters too, so none of the counted sessions stays hidden.
    pub(super) fn set_attention_only(&mut self, on: bool) {
        self.filters = Filters {
            attention: on,
            ..Default::default()
        };
    }

    fn rows(&mut self, sessions: &[Session]) -> &[Row] {
        if self.cached.as_ref().is_none_or(|(f, _)| f != &self.filters) {
            self.cached = Some((self.filters.clone(), visible_rows(sessions, &self.filters)));
            self.shown = None;
        }
        if self.shown.is_none() {
            // A search or filter shows every match, so groups count as open without changing `groups`.
            let forced = self.filters.is_active();
            let now = SystemTime::now();
            self.shown = Some(shown_rows(
                &self.cached.as_ref().unwrap().1,
                |i| forced || self.groups.is_expanded(group_id(&sessions[i])),
                |i| display_status(&sessions[i]) == Status::Running,
                |i| needs_attention(&sessions[i], now),
            ));
        }
        self.shown.as_deref().unwrap()
    }

    fn toggle(&mut self, id: egui::Id) {
        self.groups.toggle(id);
        self.shown = None;
    }

    fn set_all(&mut self, expanded: bool) {
        self.groups.set_all(expanded);
        self.shown = None;
    }
}

#[cfg(test)]
impl List {
    /// Sets a search, two filters and an open group, and caches the rows of `sessions`.
    pub(super) fn set_view(&mut self, sessions: &[Session]) {
        self.filters.query = "find me".into();
        self.filters.role = Some("Backend".into());
        self.filters.attention = true;
        self.toggle(group_id(&sessions[0]));
        self.rows(sessions);
    }

    /// The search, role filter, attention filter, the group of `session`, and any cached rows.
    pub(super) fn view(&self, session: &Session) -> (&str, Option<&str>, bool, bool, bool) {
        (
            &self.filters.query,
            self.filters.role.as_deref(),
            self.filters.attention,
            self.groups.is_expanded(group_id(session)),
            self.cached.is_some() || self.shown.is_some(),
        )
    }
}

/// Tree rows minus the descendants of collapsed groups. `expanded(i)` says whether the group of
/// session `i` is open; `running(i)` and `attention(i)` what session `i` adds to its groups' counts.
fn shown_rows(
    tree: &[(usize, usize)],
    expanded: impl Fn(usize) -> bool,
    running: impl Fn(usize) -> bool,
    attention: impl Fn(usize) -> bool,
) -> Vec<Row> {
    let mut rows = Vec::new();
    // Session indices of the shown ancestors of the current row.
    let mut ancestors: Vec<usize> = Vec::new();
    let mut position = 0;
    while let Some(&(index, depth)) = tree.get(position) {
        ancestors.truncate(depth);
        let below = &tree[position + 1..];
        let below = &below[..below.iter().take_while(|row| row.1 > depth).count()];
        let open = !below.is_empty() && expanded(index);
        rows.push(Row {
            index,
            depth,
            parent: ancestors.last().copied(),
            descendants: below.len(),
            running: below.iter().filter(|row| running(row.0)).count(),
            attention: below.iter().filter(|row| attention(row.0)).count(),
            expanded: open,
        });
        ancestors.push(index);
        position += if open { 1 } else { 1 + below.len() };
    }
    rows
}

pub(super) fn session_list(
    ui: &mut egui::Ui,
    sessions: &[Session],
    root: &Path,
    scanned: Result<bool, &ScanError>,
    selected: &mut Option<Selection>,
    list: &mut List,
) {
    let forced = list.filters.is_active();
    let rows = list.rows(sessions);
    let any_open = rows.iter().any(|r| r.expanded);
    let any_group = rows.iter().any(|r| r.descendants > 0);
    let mut set_all = None;
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), theme::CONTROL_HEIGHT),
        Layout::right_to_left(Align::Center),
        |ui| {
            let enabled = any_group && !forced;
            let (icon, label) = if any_open {
                (icons::CHEVRON_RIGHT, "Collapse all")
            } else {
                (icons::CHEVRON_DOWN, "Expand all")
            };
            let tip = match (forced, any_group, any_open) {
                (true, ..) => "Search and filters show every match",
                (_, false, _) => "No subagents",
                (_, _, true) => "Show only top-level sessions",
                _ => "Show every subagent",
            };
            ui.add_enabled_ui(enabled, |ui| {
                let button = widgets::button(ui, Some(icon), label);
                let button = if enabled {
                    button.on_hover_text(tip)
                } else {
                    button.on_disabled_hover_text(tip)
                };
                if button.clicked() {
                    set_all = Some(!any_open);
                }
            });
            widgets::search_field(ui, &mut list.filters.query, "Search sessions");
        },
    );
    if let Some(expanded) = set_all {
        list.set_all(expanded);
    }
    ui.add_space(theme::S2);
    list.filters.show(ui, sessions);
    ui.add_space(theme::S3);
    let root_text = root.to_string_lossy();
    let message = match scanned {
        Err(ScanError::UnreadableFolder) => Some((
            icons::ALERT,
            "Folder not readable",
            Some(root_text.as_ref()),
        )),
        Err(ScanError::Disconnected) => Some((icons::ALERT, "Refresh error", None)),
        Ok(false) => Some((icons::LOADER, "Scanning", None)),
        Ok(true) if sessions.is_empty() => {
            Some((icons::INBOX, "No sessions found", Some(root_text.as_ref())))
        }
        Ok(true) => None,
    };
    if let Some((icon, title, detail)) = message {
        widgets::empty_state(ui, icon, title, detail);
        return;
    }

    let rows = list.rows(sessions);
    if rows.is_empty() {
        widgets::empty_state(ui, icons::SEARCH, "No matching sessions", None);
        return;
    }
    let now = SystemTime::now();
    let today = localtime::seconds(now, localtime::utc_offset(now)).div_euclid(86_400);
    // Rows touch, so tree rails run unbroken from one row to the next.
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut to_toggle = None;
    ScrollArea::vertical().id_salt("sessions_scroll").show_rows(
        ui,
        theme::ROW_HEIGHT,
        rows.len(),
        |ui, range| {
            for position in range {
                let row = rows[position];
                let session = &sessions[row.index];
                let status = display_status(session);
                let name = display_name(session);
                let (clicked, toggle) = ui
                    .scope(|ui| {
                        if let Some(parent) = row.parent {
                            // Shares the parent chevron's animation, so children fade in as it turns.
                            let fade = motion::select(
                                ui.ctx(),
                                group_id(&sessions[parent]).with("expand"),
                                true,
                            );
                            ui.multiply_opacity(fade);
                        }
                        let quiet = quiet(status, session.last_activity, now, row.running, forced);
                        session_row(
                            ui,
                            session,
                            status,
                            quiet.as_deref(),
                            &name,
                            &row,
                            forced,
                            sibling_rails(rows, position),
                            today,
                            session.last_activity.and_then(localtime::utc_offset),
                            is_selected(selected.as_ref(), session),
                        )
                    })
                    .inner;
                if clicked {
                    *selected = Some((session.provider, session.row_key().to_owned()));
                }
                if toggle {
                    to_toggle = Some(group_id(session));
                }
            }
        },
    );
    if let Some(id) = to_toggle {
        list.toggle(id);
    }
}

/// For the row at `position`, whether each rail column (0 = children of a root) continues
/// below it: the ancestor at that level, or the row itself for its own level, has a later
/// sibling. Scans forward only until every level is settled, so it is cheap per visible row.
fn sibling_rails(rows: &[Row], position: usize) -> [bool; 4] {
    let mut rails = [false; 4];
    let mut open = rows[position].depth.min(4);
    for &Row { depth, .. } in &rows[position + 1..] {
        if open == 0 {
            break;
        }
        // The first later row at depth <= level settles that level (and every deeper one).
        if depth <= open {
            if depth > 0 {
                rails[depth - 1] = true;
            }
            open = depth.saturating_sub(1);
        }
    }
    rails
}

/// Filtered sessions as one tree, newest activity first among siblings, with each row's depth.
/// The tree is built from visible rows only, so a child whose parent is filtered out is a root.
fn visible_rows(sessions: &[Session], filters: &Filters) -> Vec<(usize, usize)> {
    let query = filters.query.trim().to_lowercase();
    let mut rows: Vec<_> = sessions
        .iter()
        .enumerate()
        .map(|(i, session)| (session, display_status(session), i))
        .filter(|(session, status, _)| filters.matches(session, *status, &query))
        .map(|(session, _, i)| (session, i, display_name(session)))
        .collect();
    rows.sort_by(|(left, _, left_name), (right, _, right_name)| {
        (Reverse(left.last_activity), left_name, &left.id).cmp(&(
            Reverse(right.last_activity),
            right_name,
            &right.id,
        ))
    });
    let order = tree::order(&rows.iter().map(|row| row.0).collect::<Vec<_>>());
    order.into_iter().map(|(i, d)| (rows[i].1, d)).collect()
}

#[allow(clippy::too_many_arguments)]
fn session_row(
    ui: &mut egui::Ui,
    session: &Session,
    status: Status,
    quiet: Option<&str>,
    name: &str,
    row: &Row,
    forced: bool,
    rails: [bool; 4],
    today: i128,
    utc_offset: Option<i64>,
    selected: bool,
) -> (bool, bool) {
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), theme::ROW_HEIGHT));
    let id = ui.make_persistent_id((provider_name(session.provider), session.row_key()));
    let response = ui.interact(rect, id, egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, name)
    });
    widgets::row_background(
        ui,
        rect.shrink2(egui::vec2(0.0, 1.0)),
        id,
        response.hovered(),
        selected,
        response.has_focus(),
    );
    // Every row has a 16 pt disclosure slot; children's rails descend from its center.
    let depth = row.depth.min(4);
    let has_group = row.descendants > 0;
    let x0 = rect.left() + theme::S1;
    let slot_left = x0 + 16.0 * depth as f32;
    let text_left = slot_left + 16.0;
    let end = if has_group {
        slot_left - theme::S1
    } else {
        text_left - theme::S1
    };
    widgets::tree_guides(ui.painter(), rect, depth, 16.0, x0, end, &rails);
    let mut toggle = false;
    if response.has_focus() && has_group && !forced {
        // Keep Left/Right for the group instead of moving focus.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            )
        });
        let (left, right) = ui.input(|i| {
            (
                i.modifiers.is_none() && i.key_pressed(egui::Key::ArrowLeft),
                i.modifiers.is_none() && i.key_pressed(egui::Key::ArrowRight),
            )
        });
        toggle = if row.expanded { left } else { right };
    }

    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .id_salt((id, "status"))
            .max_rect(rect.shrink2(egui::vec2(theme::S3, 0.0)))
            .layout(Layout::right_to_left(Align::Center)),
    );
    widgets::status_pill(&mut right, status);
    let metadata = [
        provider_name(session.provider),
        &row_metadata(session, name, quiet, today, utc_offset),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    // The bare attention number and its full words, when the row is too narrow for them.
    let mut short = None;
    if has_group && !row.expanded {
        right.style_mut().interaction.selectable_labels = false;
        let small =
            |text: String, color| Label::new(RichText::new(text).size(theme::SMALL).color(color));
        right.add_space(theme::S2);
        let count = row.descendants;
        right.add(small(
            format!("{count} subagent{}", if count == 1 { "" } else { "s" }),
            theme::TEXT_TERTIARY,
        ));
        if row.running > 0 {
            right.add_space(theme::S2);
            right.add(small(format!("{} running", row.running), theme::RUNNING));
            right.add_space(4.0);
            widgets::lamp(&mut right, theme::RUNNING);
        }
        if row.attention > 0 {
            let color = theme::status_color(Status::Waiting);
            let words = attention_words(row.attention);
            let font = egui::FontId::proportional(theme::SMALL);
            let width = |text: &str| {
                let text = text.to_owned();
                let galley = right.painter().layout_no_wrap(text, font.clone(), color);
                galley.size().x
            };
            let (words_width, metadata_width) = (width(&words), width(&metadata));
            // What stays for the text column beside the words, their gaps and the 10 pt lamp.
            let room = right.available_rect_before_wrap().right()
                - theme::S2
                - words_width
                - right.spacing().item_spacing.x
                - 14.0
                - theme::S2
                - text_left;
            let full = room >= metadata_width;
            let shown = if full {
                right.add_space(theme::S2);
                words.clone()
            } else {
                // Tighter than the other counts, so the metadata line keeps these points.
                right.spacing_mut().item_spacing.x = 0.0;
                row.attention.to_string()
            };
            let text = right.add(small(shown, color));
            right.add_space(4.0);
            widgets::lamp(&mut right, color);
            if !full {
                let left = egui::pos2(right.min_rect().left(), text.rect.top());
                short = Some((egui::Rect::from_min_max(left, text.rect.max), words));
            }
        }
    }
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(text_left, rect.top() + 6.0),
        egui::pos2(right.min_rect().left() - theme::S2, rect.bottom() - 6.0),
    );
    let mut text = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(text_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    text.spacing_mut().item_spacing.y = 2.0;
    text.style_mut().interaction.selectable_labels = false;
    let name_text = if depth == 0 {
        RichText::new(name).font(fonts::semibold(theme::BODY))
    } else {
        RichText::new(name).size(theme::BODY)
    };
    text.add(Label::new(name_text.color(theme::TEXT_PRIMARY)).truncate());
    text.add(
        Label::new(
            RichText::new(metadata)
                .size(theme::SMALL)
                .color(theme::TEXT_SECONDARY),
        )
        .truncate(),
    );
    // Re-register after the child labels so the row stays the topmost click target.
    let clicked = ui.interact(rect, id, egui::Sense::click()).clicked();
    if let Some((area, words)) = short {
        // Above the row, or its tooltip never shows; hover only, so clicks still reach the row.
        let hint = ui.interact(area, id.with("attention"), egui::Sense::hover());
        hint.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &words));
        hint.on_hover_text(words);
    }
    if has_group {
        let center = egui::pos2(slot_left + 8.0, rect.center().y);
        let ctx = ui.ctx().clone();
        let open = motion::select(&ctx, group_id(session).with("expand"), row.expanded);
        let (hover, color) = if forced {
            (0.0, theme::TEXT_TERTIARY)
        } else {
            let hit =
                egui::Rect::from_center_size(center, egui::vec2(24.0, theme::ROW_HEIGHT - 2.0));
            // CLICK without FOCUSABLE keeps the Tab order on rows.
            let chevron = ui.interact(hit, id.with("chevron"), egui::Sense::CLICK);
            let words = if row.expanded {
                "Collapse subagents"
            } else {
                "Expand subagents"
            };
            chevron.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, words));
            let chevron = chevron
                .on_hover_text(words)
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            toggle |= chevron.clicked();
            let hover = motion::hover(&ctx, id.with("chevron-hover"), chevron.hovered());
            (
                hover,
                theme::TEXT_SECONDARY.lerp_to_gamma(theme::TEXT_PRIMARY, hover),
            )
        };
        let painter = ui.painter();
        painter.rect_filled(
            egui::Rect::from_center_size(center, egui::Vec2::splat(20.0)),
            theme::R_SM,
            theme::CONTROL_HOVER.gamma_multiply(hover),
        );
        let galley =
            painter.layout_no_wrap(icons::CHEVRON_RIGHT.to_owned(), fonts::icon(14.0), color);
        let angle = open * std::f32::consts::FRAC_PI_2;
        let pos = center - egui::emath::Rot2::from_angle(angle) * (galley.size() / 2.0);
        painter.add(egui::epaint::TextShape::new(pos, galley, color).with_angle(angle));
    }
    (clicked, toggle)
}

/// What replaces the time of a Running row with no sign of life; a hint, not a status.
fn quiet(
    status: Status,
    last_activity: Option<SystemTime>,
    now: SystemTime,
    running_below: usize,
    forced: bool,
) -> Option<String> {
    // Search and filters hide children, so `running_below` would be wrong.
    if status != Status::Running || running_below > 0 || forced {
        return None;
    }
    let minutes = now.duration_since(last_activity?).ok()?.as_secs() / 60;
    match minutes {
        0..10 => None,
        10..60 => Some(format!("quiet {minutes} min")),
        _ => Some(format!("quiet {} h", minutes / 60)),
    }
}

fn row_metadata(
    session: &Session,
    name: &str,
    quiet: Option<&str>,
    today: i128,
    utc_offset: Option<i64>,
) -> String {
    let role = present(session.role.as_deref()).filter(|role| {
        !name.match_indices(role.trim()).any(|(start, matched)| {
            let before = name[..start].chars().next_back();
            let after = name[start + matched.len()..].chars().next();
            !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
        })
    });
    let activity = session
        .last_activity
        .map(|time| formatted_time(time, Some(today), utc_offset));
    [
        role,
        present(session.model.as_deref()),
        quiet.or(activity.as_deref()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

pub(super) fn session_details(
    ui: &mut egui::Ui,
    sessions: &[Session],
    selected: &mut Option<Selection>,
) {
    let Some(session) = sessions
        .iter()
        .find(|session| is_selected(selected.as_ref(), session))
    else {
        widgets::empty_state(ui, icons::POINTER, "Select a session to view details", None);
        return;
    };
    let mut key = DefaultHasher::new();
    (provider_name(session.provider), session.row_key()).hash(&mut key);
    let opacity = motion::fade(ui.ctx(), ui.scope_id().with("details-fade"), key.finish());
    ui.scope(|ui| {
        ui.set_opacity(opacity);
        ui.add(
            Label::new(
                RichText::new(display_name(session))
                    .font(fonts::semibold(theme::TITLE))
                    .color(theme::TEXT_PRIMARY),
            )
            .truncate(),
        );
        ui.add_space(theme::S1);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::S2;
            widgets::status_pill(ui, display_status(session));
            egui::Frame::new()
                .fill(theme::CONTROL)
                .corner_radius(theme::R_PILL)
                .inner_margin(Margin::symmetric(theme::M2, 3))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(provider_name(session.provider))
                            .size(theme::SMALL)
                            .color(theme::TEXT_SECONDARY),
                    );
                });
        });
        ui.add_space(theme::S2);
        ScrollArea::vertical()
            .id_salt((
                "details_scroll",
                provider_name(session.provider),
                session.row_key(),
            ))
            .auto_shrink([false, false])
            .show(ui, |ui| show_details(ui, sessions, session, selected));
    });
}

fn show_details(
    ui: &mut egui::Ui,
    sessions: &[Session],
    session: &Session,
    selected: &mut Option<Selection>,
) {
    let provider = provider_name(session.provider);
    let id = session.provider_id();
    widgets::section_heading(ui, None, "Session");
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
    widgets::property_row(ui, id_label, |ui| {
        mono(ui, id.unwrap_or(NA));
        if let Some(id) = id {
            widgets::copy_button(ui, "Copy ID", id);
        }
    });
    widgets::property_row(ui, "Status", |ui| {
        widgets::status_pill(ui, display_status(session));
    });

    widgets::section_heading(ui, None, "Place");
    widgets::property_row(ui, "Working directory", |ui| {
        mono(ui, present(session.cwd.as_deref()).unwrap_or(NA));
    });
    field(ui, "Current task", session.task_id.as_deref());

    widgets::section_heading(ui, None, "Time");
    for (label, time) in [
        ("Start time", session.start),
        ("Last activity", session.last_activity),
    ] {
        let time = time.map(|time| formatted_time(time, None, localtime::utc_offset(time)));
        field(ui, label, time.as_deref());
    }
    field(
        ui,
        "Duration",
        Some(&formatted_duration(session.start, session.last_activity)),
    );

    widgets::section_heading(ui, None, "Token usage");
    field(ui, "Input", Some(&input_tokens(&session.tokens)));
    field(ui, "Output", Some(&token_count(session.tokens.output)));
    field(
        ui,
        "Reasoning",
        Some(&token_count(session.tokens.reasoning)),
    );

    widgets::section_heading(ui, None, "Lineage");
    widgets::property_row(ui, "Parent session", |ui| {
        let parent = tree::recorded_parent(session, |provider, id| {
            sessions
                .iter()
                .find(|s| s.provider == provider && s.id == id)
        });
        let Some(parent) = parent else {
            mono(ui, present(session.parent_id.as_deref()).unwrap_or(NA));
            return;
        };
        if ui.link(display_name(parent)).clicked() {
            *selected = Some((parent.provider, parent.row_key().to_owned()));
        }
    });
    field(ui, "Git branch / worktree", session.git_branch.as_deref());

    if session.provider == Provider::Claude
        && session.parent_id.is_none()
        && let Some(id) = id
    {
        ui.add_space(theme::S4);
        let command = format!("claude --resume {id}");
        // Only offer a shell command for ids that cannot inject anything.
        if id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            ui.horizontal_wrapped(|ui| {
                egui::Frame::new()
                    .fill(theme::CONTROL)
                    .corner_radius(theme::R_MD)
                    .inner_margin(Margin::symmetric(theme::M2, 4))
                    .show(ui, |ui| mono(ui, &command));
                widgets::copy_button(ui, "Copy command", &command);
            });
        }
    }
    if session.provider == Provider::Codex
        && let Some(id) = id
        // Only hand the OS a URL built from an id that cannot inject anything.
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        ui.add_space(theme::S4);
        if widgets::primary_button(ui, Some(icons::EXTERNAL_LINK), "Open in Codex")
            .on_hover_text("Opens the thread in the Codex desktop app. MAX sends nothing to it.")
            .clicked()
        {
            open_url(&format!("codex://threads/{id}"));
        }
    }
}

pub(super) fn open_url(url: &str) {
    // shortcut: launch errors are ignored; show them in the UI if users report silent failures
    let _ = std::process::Command::new(opener()).arg(url).spawn();
}

/// A full path on Windows: by bare name it looks next to max.exe first (`proc.rs` does it for git).
fn opener() -> PathBuf {
    if cfg!(windows) {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        Path::new(&root).join("explorer.exe")
    } else if cfg!(target_os = "macos") {
        "open".into()
    } else {
        "xdg-open".into()
    }
}

fn mono(ui: &mut egui::Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).monospace().color(theme::TEXT_PRIMARY)).wrap());
}

fn field(ui: &mut egui::Ui, label: &str, value: Option<&str>) {
    widgets::property_row(ui, label, |ui| {
        let text = present(value).unwrap_or(NA);
        ui.add(Label::new(RichText::new(text).color(theme::TEXT_PRIMARY)).wrap());
    });
}

pub(super) fn provider_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude Code",
        Provider::Codex => "Codex",
    }
}

fn is_selected(selected: Option<&Selection>, session: &Session) -> bool {
    selected.is_some_and(|(provider, id)| {
        *provider == session.provider
            && (session.provider_id() == Some(id.as_str()) || session.task_id.as_ref() == Some(id))
    })
}

fn present(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.trim().is_empty())
}

fn display_name(session: &Session) -> Cow<'_, str> {
    if let Some(name) = present(session.name.as_deref()) {
        // Subagents read "Name · role", like "Kuhn · reader".
        if session.parent_id.is_some()
            && let Some(role) = present(session.role.as_deref())
        {
            return format!("{name} · {role}").into();
        }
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
    if session.provider_id().is_none() {
        return session.row_key().into();
    }
    let short_id = session.short_id();
    if session.provider == Provider::Claude && session.parent_id.is_some() {
        return format!("Subagent {short_id}").into();
    }
    short_id.into()
}

pub(super) fn token_count(value: Option<u64>) -> String {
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

pub(super) fn input_tokens(tokens: &Tokens) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[cfg(windows)]
    #[test]
    fn links_open_with_the_system_explorer_by_full_path() {
        let program = opener();
        assert!(program.is_absolute() && program.is_file(), "{program:?}");
    }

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
    fn selected_pending_task_acquires_its_provider_actions() {
        let mut worker = crate::starter::TaskEntry {
            task_id: "TASK-042".into(),
            ..Default::default()
        };
        let pending = worker.session();
        let selected = (pending.provider, pending.row_key().to_owned());
        assert_eq!(display_name(&pending), "TASK-042");
        assert_eq!(pending.provider_id(), None);
        let id = "12345678-1234-4234-8234-123456789012";
        worker.thread_id = Some(id.into());
        let session = worker.session();
        assert!(is_selected(Some(&selected), &session));
        assert_eq!(session.provider_id(), Some(id));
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
        session.provider = Provider::Claude;
        session.parent_id = Some("parent".into());
        assert_eq!(display_name(&session), "Subagent αβγδεζηθ");
        session.name = Some("Kuhn".into());
        session.role = Some("reader".into());
        assert_eq!(display_name(&session), "Kuhn · reader");
    }

    #[test]
    fn reuses_large_tree_until_invalidated() {
        let rows: Vec<_> = (0..5000)
            .map(|i| Session {
                id: i.to_string(),
                parent_id: (i > 0).then(|| "0".into()),
                ..session()
            })
            .collect();
        let mut list = List::default();
        assert_eq!(list.rows(&rows).len(), 1);
        assert_eq!(list.rows(&rows)[0].descendants, 4999);
        list.set_all(true);
        assert_eq!(list.rows(&rows).len(), 5000);
        assert_eq!(list.rows(&rows).as_ptr(), list.rows(&rows).as_ptr());
        egui::__run_test_ui(|ui| {
            ui.set_max_height(480.0);
            ScrollArea::vertical().show_rows(ui, theme::ROW_HEIGHT, rows.len(), |_, range| {
                assert!(range.len() <= 13)
            });
        });
        list.filters.query = "no match".into();
        assert!(list.rows(&rows).is_empty());
        list.invalidate();
        assert!(list.cached.is_none() && list.shown.is_none());
    }

    fn failed(id: &str, age: u64) -> Session {
        Session {
            id: id.into(),
            name: Some(id.into()),
            task_state: Some(crate::model::TaskState::Failed),
            last_activity: Some(SystemTime::now() - Duration::from_secs(age)),
            ..session()
        }
    }

    #[test]
    fn attention_takes_recent_sessions_with_a_status_that_waits_for_the_user() {
        use crate::model::{ProcState, TaskState, TurnState};
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let at = |age| Some(now - Duration::from_secs(age));
        let with = |proc_state, turn_state, task_state| Session {
            proc_state,
            turn_state,
            task_state,
            last_activity: at(60),
            ..session()
        };
        let task = |state| with(ProcState::Unknown, TurnState::Unknown, Some(state));
        for wanted in [
            task(TaskState::Question),
            task(TaskState::Blocked),
            task(TaskState::Partial),
            task(TaskState::Failed),
            with(
                ProcState::Alive,
                TurnState::Failed { rate_limited: true },
                None,
            ),
            with(ProcState::Dead, TurnState::InProgress, None),
        ] {
            assert!(needs_attention(&wanted, now), "{wanted:?}");
        }
        for unwanted in [
            task(TaskState::Completed),
            with(ProcState::Alive, TurnState::InProgress, None),
            with(ProcState::Alive, TurnState::Done, None),
            with(ProcState::Unknown, TurnState::Unknown, None),
        ] {
            assert!(!needs_attention(&unwanted, now), "{unwanted:?}");
        }
        // Only a stopped Claude subagent is left out; its pill still reads Interrupted.
        let stopped = (ProcState::Alive, TurnState::Interrupted);
        let died = (ProcState::Dead, TurnState::InProgress);
        for (provider, parent, (proc_state, turn_state), wanted) in [
            (Provider::Claude, Some("lead"), stopped, false),
            (Provider::Claude, Some("lead"), died, true),
            (Provider::Claude, None, stopped, true),
            (Provider::Codex, None, stopped, true),
            (Provider::Codex, Some("lead"), stopped, true),
        ] {
            let session = Session {
                provider,
                parent_id: parent.map(Into::into),
                ..with(proc_state, turn_state, None)
            };
            assert_eq!(needs_attention(&session, now), wanted, "{session:?}");
        }
        let day = 24 * 60 * 60;
        let mut session = task(TaskState::Failed);
        for (time, wanted) in [(at(day), true), (at(day + 1), false), (None, false)] {
            session.last_activity = time;
            assert_eq!(needs_attention(&session, now), wanted, "{time:?}");
        }
        assert_eq!(attention_words(1), "1 needs attention");
        assert_eq!(attention_words(12), "12 need attention");
    }

    #[test]
    fn attention_filter_keeps_only_those_sessions_and_collapsed_parents_count_them() {
        let child = |session: Session| Session {
            parent_id: Some("p".into()),
            ..session
        };
        let sessions = [
            failed("p", 60),
            child(failed("new", 60)),
            child(failed("old", 2 * 24 * 60 * 60)),
            Session {
                id: "quiet".into(),
                ..session()
            },
        ];
        let mut list = List::default();
        let parent = *list.rows(&sessions).iter().find(|r| r.index == 0).unwrap();
        // The parent's own status is on its pill; the count is for what it hides.
        assert_eq!((parent.descendants, parent.attention), (2, 1));
        list.set_attention_only(true);
        assert!(list.filters.is_active());
        let shown: Vec<_> = list.rows(&sessions).iter().map(|r| r.index).collect();
        assert_eq!(shown, [0, 1]);
        list.filters = Filters::default(); // what `Clear filters` does
        assert_eq!(list.rows(&sessions).len(), 2);

        // A search and filters that hide them are cleared by the click, both ways.
        let hiding = Filters {
            query: "quiet".into(),
            status: Some("Unknown".into()),
            provider: Some("Claude Code".into()),
            model: Some("none".into()),
            role: Some("none".into()),
            attention: false,
        };
        list.filters = hiding.clone();
        assert!(list.rows(&sessions).is_empty());
        list.set_attention_only(true);
        let shown: Vec<_> = list.rows(&sessions).iter().map(|r| r.index).collect();
        assert_eq!(shown, [0, 1]);
        list.filters = Filters {
            attention: true,
            ..hiding
        };
        list.set_attention_only(false);
        assert!(!list.filters.is_active());
        assert_eq!(list.rows(&sessions).len(), 2);
    }

    #[test]
    fn collapsed_row_shows_attention_words_only_with_room_for_its_metadata() {
        let sessions = [
            failed("p", 60),
            Session {
                parent_id: Some("p".into()),
                ..failed("c", 60)
            },
        ];
        for (width, words) in [(640.0, true), (400.0, false)] {
            let ctx = egui::Context::default();
            fonts::install(&ctx);
            ctx.enable_accesskit();
            let mut list = List::default();
            let mut selected = None;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 600.0),
                )),
                ..Default::default()
            };
            let mut frame = |events| {
                let input = egui::RawInput {
                    events,
                    ..input.clone()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    session_list(
                        ui,
                        &sessions,
                        Path::new("example"),
                        Ok(true),
                        &mut selected,
                        &mut list,
                    );
                });
                out.textures_delta.clear();
                out.platform_output.accesskit_update
            };
            frame(Vec::new());
            let nodes = frame(Vec::new()).unwrap().nodes;
            let texts: Vec<_> = nodes
                .iter()
                .filter_map(|(_, node)| node.value().or(node.label()))
                .collect();
            assert!(texts.contains(&"1 needs attention"), "{width}: {texts:?}");
            assert_eq!(!texts.contains(&"1"), words, "{width}: {texts:?}");
            // The bare number's tooltip area lies above the row; a click there still selects it.
            let number = nodes.iter().find(|(_, node)| node.value() == Some("1"));
            if let Some(b) = number.and_then(|(_, node)| node.bounds()) {
                let at = egui::pos2((b.x0 + b.x1) as f32 / 2.0, (b.y0 + b.y1) as f32 / 2.0);
                let press = |pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                frame(vec![
                    egui::Event::PointerMoved(at),
                    press(true),
                    press(false),
                ]);
                assert!(selected.is_some());
            }
        }
    }

    #[test]
    fn default_list_width_keeps_the_metadata_line_whole_beside_attention() {
        use crate::model::{ProcState, TurnState};
        // The list panel minus the frames listed at `LIST_WIDTH`.
        let width = super::super::LIST_WIDTH - 56.0;
        for (running, model, words) in [(2, "claude-sonnet-5-6", false), (0, "sonnet", true)] {
            let parent = Session {
                provider: Provider::Claude,
                model: Some(model.into()),
                role: None,
                proc_state: ProcState::Alive,
                turn_state: TurnState::InProgress,
                task_state: None,
                // Old enough for the longest line, with the date.
                last_activity: Some(UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
                ..failed("p", 0)
            };
            let child = |i: usize| Session {
                provider: Provider::Claude,
                parent_id: Some("p".into()),
                proc_state: if i < running {
                    ProcState::Alive
                } else {
                    ProcState::Unknown
                },
                turn_state: if i < running {
                    TurnState::InProgress
                } else {
                    TurnState::Unknown
                },
                task_state: (i >= 4).then_some(crate::model::TaskState::Failed),
                ..failed(&i.to_string(), 60)
            };
            let sessions: Vec<_> = std::iter::once(parent).chain((0..6).map(child)).collect();
            let ctx = egui::Context::default();
            fonts::install(&ctx);
            theme::apply(&ctx);
            let mut list = List::default();
            let mut selected = None;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 600.0),
                )),
                ..Default::default()
            };
            let mut shapes = Vec::new();
            for _ in 0..2 {
                let mut out = ctx.run_ui(input.clone(), |ui| {
                    session_list(
                        ui,
                        &sessions,
                        Path::new("example"),
                        Ok(true),
                        &mut selected,
                        &mut list,
                    );
                });
                out.textures_delta.clear();
                shapes = out.shapes;
            }
            let texts: Vec<_> = shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some((text.galley.text(), text.galley.elided)),
                    _ => None,
                })
                .collect();
            let line = texts
                .iter()
                .find(|(text, _)| text.starts_with("Claude Code · "));
            assert!(matches!(line, Some((_, false))), "{running}: {texts:?}");
            let shown = texts.iter().any(|(text, _)| *text == "2 need attention");
            assert_eq!(shown, words, "{running}: {texts:?}");
        }
    }

    #[test]
    fn the_list_shows_quiet_only_without_a_running_child_or_a_filter() {
        use crate::model::ProcState;
        let running = |id: &str, age| Session {
            proc_state: ProcState::Alive,
            turn_state: TurnState::InProgress,
            task_state: None,
            ..failed(id, age)
        };
        let filtered = Filters {
            status: Some("Running".into()),
            ..Default::default()
        };
        for (child, filters, wanted) in [
            (TurnState::InProgress, Filters::default(), false),
            (TurnState::Done, Filters::default(), true),
            (TurnState::Done, filtered, false),
        ] {
            let sessions = [
                running("lead", 30 * 60 + 5),
                Session {
                    parent_id: Some("lead".into()),
                    turn_state: child,
                    ..running("child", 60)
                },
            ];
            let ctx = egui::Context::default();
            fonts::install(&ctx);
            let mut list = List {
                filters,
                ..Default::default()
            };
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let root = Path::new("example");
                session_list(ui, &sessions, root, Ok(true), &mut None, &mut list);
            });
            out.textures_delta.clear();
            let quiet = out.shapes.iter().any(|clipped| {
                matches!(&clipped.shape, egui::Shape::Text(text)
                    if text.galley.text().ends_with("quiet 30 min"))
            });
            assert_eq!(quiet, wanted, "{child:?}");
        }
    }

    #[test]
    fn shown_rows_hide_collapsed_descendants() {
        // a(0) b(1) c(2) d(1) e(0) f(1)
        let tree: Vec<_> = [0, 1, 2, 1, 0, 1].into_iter().enumerate().collect();
        let shown =
            |open: &[usize]| shown_rows(&tree, |i| open.contains(&i), |i| i == 2, |i| i == 3);
        let rows = shown(&[]);
        assert_eq!(rows.iter().map(|r| r.index).collect::<Vec<_>>(), [0, 4]);
        assert_eq!((rows[0].descendants, rows[0].running), (3, 1));
        assert_eq!((rows[1].descendants, rows[1].running), (1, 0));
        assert_eq!((rows[0].attention, rows[1].attention), (1, 0));
        assert!(rows.iter().all(|r| !r.expanded && r.parent.is_none()));

        let rows = shown(&[0]);
        assert_eq!(
            rows.iter().map(|r| r.index).collect::<Vec<_>>(),
            [0, 1, 3, 4]
        );
        assert!(rows[0].expanded && !rows[1].expanded);
        assert_eq!(rows[1].descendants, 1);
        assert_eq!((rows[1].parent, rows[2].parent), (Some(0), Some(0)));

        let rows = shown(&[0, 1, 4]);
        let parents: Vec<_> = rows.iter().map(|r| r.parent).collect();
        assert_eq!(parents, [None, Some(0), Some(1), Some(0), None, Some(4)]);
        assert!(!rows[2].expanded && !rows[3].expanded && !rows[5].expanded); // leaves
    }

    #[test]
    fn search_and_filters_force_groups_open_without_losing_state() {
        let sessions = [
            Session {
                id: "p".into(),
                name: Some("parent".into()),
                ..session()
            },
            Session {
                id: "c1".into(),
                name: Some("alpha".into()),
                parent_id: Some("p".into()),
                ..session()
            },
            Session {
                id: "c2".into(),
                name: Some("beta".into()),
                parent_id: Some("p".into()),
                ..session()
            },
        ];
        let mut list = List::default();
        assert_eq!(list.rows(&sessions).len(), 1);
        list.filters.query = "alpha".into();
        let rows = list.rows(&sessions);
        assert_eq!((rows.len(), rows[0].index), (1, 1));
        list.filters.query.clear();
        list.filters.role = Some("Backend".into());
        assert_eq!(list.rows(&sessions).len(), 3);
        list.filters.role = None;
        assert_eq!(list.rows(&sessions).len(), 1);
        list.toggle(group_id(&sessions[0]));
        assert_eq!(list.rows(&sessions).len(), 3);
        list.filters.query = "e".into(); // matches all three
        assert_eq!(list.rows(&sessions).len(), 3);
        list.filters.query.clear();
        assert_eq!(list.rows(&sessions).len(), 3);
    }

    #[test]
    fn nests_children_under_visible_parents_only() {
        let at = |seconds| Some(UNIX_EPOCH + Duration::from_secs(seconds));
        let child = |id: &str, parent: &str, seconds| Session {
            id: id.into(),
            name: Some(id.into()),
            parent_id: Some(parent.into()),
            role: Some("reader".into()),
            last_activity: at(seconds),
            ..session()
        };
        let list = [
            child("old", "p", 1),
            Session {
                id: "p".into(),
                name: Some("p".into()),
                last_activity: at(2),
                ..session()
            },
            child("new", "p", 3),
            child("solo", "gone", 4),
        ];
        let ids = |filters: &Filters| -> Vec<(String, usize)> {
            visible_rows(&list, filters)
                .into_iter()
                .map(|(i, depth)| (list[i].id.clone(), depth))
                .collect()
        };
        let row = |id: &str, depth| (id.to_owned(), depth);
        assert_eq!(
            ids(&Filters::default()),
            [row("solo", 0), row("p", 0), row("new", 1), row("old", 1)]
        );
        let filters = Filters {
            role: Some("reader".into()),
            ..Default::default()
        };
        assert_eq!(
            ids(&filters),
            [row("solo", 0), row("new", 0), row("old", 0)]
        );
    }

    #[test]
    fn sibling_rails_look_ahead_only_as_far_as_needed() {
        let rows_at = |depths: &[usize]| -> Vec<Row> {
            depths
                .iter()
                .map(|&depth| Row {
                    depth,
                    ..Default::default()
                })
                .collect()
        };
        // a(0) b(1) c(2) d(1) e(0): depths of a small tree, indices irrelevant.
        let rows = rows_at(&[0, 1, 2, 1, 0]);
        let rails = |i| sibling_rails(&rows, i);
        assert_eq!(rails(0), [false; 4]);
        assert_eq!(rails(1), [true, false, false, false]); // d follows b
        assert_eq!(rails(2), [true, false, false, false]); // c ends b's group; d follows b
        let rows = rows_at(&[0, 1, 2, 1]);
        assert_eq!(sibling_rails(&rows, 2), [true, false, false, false]);
        assert_eq!(sibling_rails(&rows, 3), [false; 4]);
        let rows = rows_at(&[0, 1, 2, 2]);
        assert_eq!(sibling_rails(&rows, 2), [false, true, false, false]); // c has a sibling
        assert_eq!(sibling_rails(&rows, 3), [false; 4]);
    }

    #[test]
    fn row_metadata_omits_repeated_role_and_missing_fields() {
        let mut session = session();
        session.name = None;
        session.last_activity = Some(UNIX_EPOCH);
        assert_eq!(
            row_metadata(&session, &display_name(&session), None, 0, Some(3600)),
            "gpt-6.2-sol · 01:00:00"
        );
        assert_eq!(
            row_metadata(&session, "x", Some("quiet 23 min"), 0, Some(3600)),
            "Backend · gpt-6.2-sol · quiet 23 min"
        );
        session.model = Some(" ".into());
        session.last_activity = None;
        assert_eq!(
            row_metadata(&session, "Backendless", None, 0, None),
            "Backend"
        );
        assert_eq!(row_metadata(&session, "Backend", None, 0, None), "");
    }

    #[test]
    fn only_a_silent_running_session_without_running_children_reads_quiet() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let after = |minutes: u64| Some(now - Duration::from_secs(minutes * 60));
        let running = |at, below, forced| quiet(Status::Running, at, now, below, forced);
        for (minutes, wanted) in [
            (9, None),
            (10, Some("quiet 10 min")),
            (59, Some("quiet 59 min")),
            (60, Some("quiet 1 h")),
            (179, Some("quiet 2 h")),
        ] {
            assert_eq!(running(after(minutes), 0, false).as_deref(), wanted);
        }
        assert_eq!(running(after(30), 1, false), None);
        assert_eq!(running(after(30), 0, true), None);
        assert_eq!(running(None, 0, false), None);
        assert_eq!(running(Some(now + Duration::from_secs(60)), 0, false), None);
        assert_eq!(quiet(Status::Idle, after(30), now, 0, false), None);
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
    fn details_link_a_listed_parent_from_the_keyboard() {
        use Provider::{Claude, Codex};
        use egui::accesskit::Role;
        // (child, its parent's provider, search that hides the parent, linked)
        for (child, parent, query, linked) in [
            (Claude, Claude, "", true),
            (Codex, Claude, "", true),
            (Claude, Claude, "child", true),
            (Claude, Codex, "", false),
        ] {
            let named = |provider, id: &str, name: &str| Session {
                provider,
                id: id.into(),
                name: Some(name.into()),
                role: None,
                task_id: None,
                ..session()
            };
            let sessions = [
                named(parent, "p1", "lead"),
                Session {
                    parent_id: Some("p1".into()),
                    ..named(child, "c1", "child")
                },
            ];
            let ctx = egui::Context::default();
            fonts::install(&ctx);
            ctx.enable_accesskit();
            let mut list = List::default();
            list.filters.query = query.into();
            let mut selected = Some((child, "c1".to_owned()));
            let mut frame = |selected: &mut Option<Selection>, key: Option<egui::Key>| {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 1000.0),
                    )),
                    events: key
                        .map(|key| egui::Event::Key {
                            key,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: Default::default(),
                        })
                        .into_iter()
                        .collect(),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    ui.columns(2, |columns| {
                        let root = Path::new("example");
                        let ui = &mut columns[0];
                        session_list(ui, &sessions, root, Ok(true), selected, &mut list);
                        session_details(&mut columns[1], &sessions, selected);
                    });
                });
                out.textures_delta.clear();
                out.platform_output.accesskit_update.unwrap()
            };
            let nodes = frame(&mut selected, None).nodes;
            let link = nodes.iter().find(|(_, node)| node.role() == Role::Link);
            assert_eq!(link.is_some(), linked, "{child:?} {query}");
            let Some((link, node)) = link else {
                assert!(nodes.iter().any(|(_, node)| node.value() == Some("p1")));
                continue;
            };
            assert_eq!(node.label(), Some("lead"));
            // Enter only on the link: other details buttons open external programs.
            let focused =
                (0..40).any(|_| frame(&mut selected, Some(egui::Key::Tab)).focus == *link);
            assert!(focused, "Tab never reached the link");
            frame(&mut selected, Some(egui::Key::Enter));
            assert_eq!(selected, Some((parent, "p1".to_owned())));
            // The parent's details, with the list's search and rows left as they were.
            let nodes = frame(&mut selected, None).nodes;
            assert!(nodes.iter().all(|(_, node)| node.role() != Role::Link));
            assert!(nodes.iter().any(|(_, node)| node.value() == Some("p1")));
            assert_eq!(list.filters.query, query);
            assert!(!list.rows(&sessions).iter().any(|row| row.expanded) || !query.is_empty());
        }
    }

    #[test]
    fn shows_utc_dates_for_earlier_activity_and_details() {
        let leap_day = UNIX_EPOCH + Duration::from_secs(1_709_164_800);
        assert_eq!(
            formatted_time(leap_day, None, None),
            "2024-02-29 00:00:00 UTC"
        );
        let today = localtime::seconds(leap_day, None).div_euclid(86_400);
        assert_eq!(formatted_time(leap_day, Some(today), None), "00:00:00 UTC");
        assert_eq!(
            formatted_time(UNIX_EPOCH - Duration::from_millis(1), Some(0), None),
            "1969-12-31 23:59:59 UTC"
        );
        assert_eq!(
            formatted_time(leap_day, Some(today), Some(-3600)),
            "2024-02-28 23:00:00"
        );
        assert_eq!(
            formatted_time(leap_day, Some(today - 1), Some(-3600)),
            "23:00:00"
        );
    }
}
