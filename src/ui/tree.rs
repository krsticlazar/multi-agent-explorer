use eframe::egui::{self, Align, Label, Layout, RichText, ScrollArea};

use crate::{
    model::{Provider, Session},
    status::display_status,
};

use super::{
    explorer::{Selection, display_name, is_selected, present},
    status_label, theme,
};

const CARD: egui::Vec2 = egui::vec2(280.0, 62.0);
const STEP: f32 = 28.0;
const GAP: f32 = 8.0;

#[derive(Debug, PartialEq, Eq)]
struct Tree {
    roots: Vec<usize>,
    children: Vec<Vec<usize>>,
}

/// Parent edges come only from `parent_id`, plus one starter edge: Codex workers with a
/// task go under the single Claude session whose role is "Orchestrator".
fn build_tree(sessions: &[Session]) -> Tree {
    let find = |provider, id: &str| {
        sessions
            .iter()
            .position(|s| s.provider == provider && s.id == id)
    };
    let mut orchestrators = sessions.iter().enumerate().filter(|(_, s)| {
        s.provider == Provider::Claude
            && s.role
                .as_deref()
                .is_some_and(|r| r.eq_ignore_ascii_case("Orchestrator"))
    });
    let orchestrator = match (orchestrators.next(), orchestrators.next()) {
        (Some((i, _)), None) => Some(i),
        _ => None,
    };
    let mut parent: Vec<Option<usize>> = sessions
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let known = s.parent_id.as_deref().and_then(|id| find(s.provider, id));
            // A recorded parent that is out of view makes a root, never an Orchestrator child.
            let starter =
                (s.provider == Provider::Codex && s.task_id.is_some() && s.parent_id.is_none())
                    .then_some(orchestrator)
                    .flatten();
            known.or(starter).filter(|&p| p != i)
        })
        .collect();
    // Break cycles: a chain longer than the node count must loop.
    for i in 0..parent.len() {
        let (mut at, mut steps) = (i, 0);
        while let Some(p) = parent[at] {
            at = p;
            steps += 1;
            if steps > parent.len() {
                parent[i] = None;
                break;
            }
        }
    }
    let mut tree = Tree {
        roots: Vec::new(),
        children: vec![Vec::new(); sessions.len()],
    };
    for (i, p) in parent.into_iter().enumerate() {
        match p {
            Some(p) => tree.children[p].push(i),
            None => tree.roots.push(i),
        }
    }
    tree
}

/// Depth-first rows as (session index, depth, parent row).
fn flatten(tree: &Tree) -> Vec<(usize, usize, Option<usize>)> {
    let mut rows = Vec::new();
    let mut stack: Vec<_> = tree.roots.iter().rev().map(|&i| (i, 0, None)).collect();
    while let Some((i, depth, parent)) = stack.pop() {
        let row = rows.len();
        rows.push((i, depth, parent));
        stack.extend(
            tree.children[i]
                .iter()
                .rev()
                .map(|&c| (c, depth + 1, Some(row))),
        );
    }
    rows
}

pub(super) fn family_tree(
    ui: &mut egui::Ui,
    sessions: &[Session],
    selected: &mut Option<Selection>,
) {
    ui.heading("Family Tree");
    ui.add_space(f32::from(theme::ROW));
    if sessions.is_empty() {
        ui.label(RichText::new("No sessions found").weak());
        return;
    }
    let rows = flatten(&build_tree(sessions));
    let depth = rows.iter().map(|r| r.1).max().unwrap_or(0);
    let size = egui::vec2(
        depth as f32 * STEP + CARD.x,
        rows.len() as f32 * (CARD.y + GAP),
    );
    ScrollArea::both()
        .id_salt("tree_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            let rects: Vec<_> = rows
                .iter()
                .enumerate()
                .map(|(n, &(_, d, _))| {
                    egui::Rect::from_min_size(
                        area.min + egui::vec2(d as f32 * STEP, n as f32 * (CARD.y + GAP)),
                        CARD,
                    )
                })
                .collect();
            let line = egui::Stroke::new(1.0, theme::TEXT_SECONDARY);
            for (n, &(_, _, parent)) in rows.iter().enumerate() {
                let Some(p) = parent else { continue };
                let x = rects[p].left() + STEP / 2.0;
                let y = rects[n].center().y;
                let painter = ui.painter();
                painter.line_segment([egui::pos2(x, rects[p].bottom()), egui::pos2(x, y)], line);
                painter.line_segment([egui::pos2(x, y), egui::pos2(rects[n].left(), y)], line);
            }
            for (&(i, _, _), &rect) in rows.iter().zip(&rects) {
                if card(
                    ui,
                    &sessions[i],
                    rect,
                    is_selected(selected.as_ref(), &sessions[i]),
                ) {
                    *selected = Some((sessions[i].provider, sessions[i].id.clone()));
                }
            }
        });
}

fn card(ui: &mut egui::Ui, session: &Session, rect: egui::Rect, selected: bool) -> bool {
    let name = display_name(session);
    let id = ui.make_persistent_id(("tree_card", session.provider as u8, &session.id));
    let response = ui.interact(rect, id, egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, &*name)
    });
    let fill = if selected {
        theme::SELECTED
    } else if response.hovered() {
        theme::HOVER
    } else {
        theme::SURFACE
    };
    ui.painter().rect_filled(rect, theme::RADIUS, fill);
    ui.painter().rect_stroke(
        rect,
        theme::RADIUS,
        theme::OUTLINE,
        egui::StrokeKind::Inside,
    );
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect.shrink2(egui::vec2(f32::from(theme::ROW), theme::INLINE))),
    );
    inner.spacing_mut().item_spacing.y = 0.0;
    inner.style_mut().interaction.selectable_labels = false;
    inner.add(Label::new(RichText::new(&*name).strong()).truncate());
    let row_height = inner.spacing().interact_size.y;
    inner.allocate_ui_with_layout(
        egui::vec2(inner.available_width(), row_height),
        Layout::right_to_left(Align::Center),
        |ui| {
            status_label(ui, display_status(session));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let model = present(session.model.as_deref()).unwrap_or("n/a");
                ui.add(Label::new(RichText::new(model).small().weak()).truncate());
            });
        },
    );
    if let Some(task) = present(session.task_id.as_deref()) {
        inner.add(Label::new(RichText::new(format!("Task {task}")).small().weak()).truncate());
    }
    ui.interact(rect, id, egui::Sense::click()).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(provider: Provider, id: &str, parent: Option<&str>) -> Session {
        Session {
            provider,
            id: id.into(),
            name: None,
            role: None,
            model: None,
            effort: None,
            cwd: None,
            git_branch: None,
            parent_id: parent.map(Into::into),
            task_id: None,
            start: None,
            last_activity: None,
            tokens: Default::default(),
            proc_state: Default::default(),
            turn_state: Default::default(),
            task_state: None,
        }
    }

    fn orchestrator(id: &str) -> Session {
        Session {
            role: Some("Orchestrator".into()),
            ..s(Provider::Claude, id, None)
        }
    }

    fn worker(id: &str) -> Session {
        Session {
            task_id: Some("TASK-1".into()),
            ..s(Provider::Codex, id, None)
        }
    }

    #[test]
    fn subagent_and_codex_child_go_under_parent() {
        let list = [
            s(Provider::Claude, "p", None),
            s(Provider::Claude, "a", Some("p")),
            s(Provider::Codex, "t", None),
            s(Provider::Codex, "c", Some("t")),
        ];
        let tree = build_tree(&list);
        assert_eq!(tree.roots, [0, 2]);
        assert_eq!(tree.children[0], [1]);
        assert_eq!(tree.children[2], [3]);
    }

    #[test]
    fn orchestrator_rule_needs_exactly_one() {
        let one = build_tree(&[
            orchestrator("o"),
            worker("w"),
            s(Provider::Codex, "x", None),
        ]);
        assert_eq!(one.children[0], [1]);
        assert_eq!(one.roots, [0, 2]);
        let two = build_tree(&[orchestrator("o"), orchestrator("p"), worker("w")]);
        assert_eq!(two.roots, [0, 1, 2]);
    }

    #[test]
    fn missing_parent_is_root() {
        let tree = build_tree(&[s(Provider::Claude, "a", Some("gone"))]);
        assert_eq!(tree.roots, [0]);
    }

    #[test]
    fn cycles_terminate_and_keep_every_node() {
        let tree = build_tree(&[
            s(Provider::Claude, "a", Some("b")),
            s(Provider::Claude, "b", Some("a")),
            s(Provider::Claude, "c", Some("c")),
        ]);
        assert_eq!(flatten(&tree).len(), 3);
        assert!(!tree.roots.is_empty());
    }
}
