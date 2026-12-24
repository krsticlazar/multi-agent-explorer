use std::cmp::Reverse;
use std::time::SystemTime;

use crate::model::{Provider, Session};

#[derive(Debug, PartialEq, Eq)]
struct Tree {
    roots: Vec<usize>,
    children: Vec<Vec<usize>>,
}

/// The recorded parent: same provider first, then a Claude session for a Codex one.
pub(super) fn recorded_parent<T>(
    session: &Session,
    find: impl Fn(Provider, &str) -> Option<T>,
) -> Option<T> {
    let id = session.parent_id.as_deref()?;
    find(session.provider, id).or_else(|| match session.provider {
        Provider::Codex => find(Provider::Claude, id),
        Provider::Claude => None,
    })
}

/// Parent edges come only from `parent_id`, plus one starter edge: Codex workers with a
/// task go under the single Claude session whose role is "Orchestrator". A Codex session's
/// parent can be a Claude session, so its own children become grandchildren of that session.
fn build_tree(sessions: &[&Session]) -> Tree {
    let index: std::collections::HashMap<_, _> = sessions
        .iter()
        .enumerate()
        .map(|(i, s)| ((s.provider as u8, s.id.as_str()), i))
        .collect();
    let find = |provider: Provider, id: &str| index.get(&(provider as u8, id)).copied();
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
            let known = recorded_parent(s, find);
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

/// Depth-first rows as (session index, depth).
fn flatten(tree: &Tree) -> Vec<(usize, usize)> {
    let mut rows = Vec::new();
    let mut stack: Vec<_> = tree.roots.iter().rev().map(|&i| (i, 0)).collect();
    while let Some((i, depth)) = stack.pop() {
        rows.push((i, depth));
        stack.extend(tree.children[i].iter().rev().map(|&c| (c, depth + 1)));
    }
    rows
}

/// Session indices in list order with their depth: each session directly follows its parent.
/// Callers pass only the visible sessions, so a child whose parent is hidden becomes a root.
/// Siblings, top-level rows included, sort by the newest activity in their whole subtree (stable,
/// so ties keep the caller's order).
pub(super) fn order(sessions: &[&Session]) -> Vec<(usize, usize)> {
    let mut tree = build_tree(sessions);
    let mut newest: Vec<Option<SystemTime>> = sessions.iter().map(|s| s.last_activity).collect();
    // Reverse pre-order visits every child before its parent.
    for (i, _) in flatten(&tree).into_iter().rev() {
        newest[i] = tree.children[i]
            .iter()
            .map(|&c| newest[c])
            .fold(newest[i], Ord::max);
    }
    for siblings in tree.children.iter_mut().chain([&mut tree.roots]) {
        siblings.sort_by_key(|&i| Reverse(newest[i]));
    }
    flatten(&tree)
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

    fn tree(list: &[Session]) -> Tree {
        build_tree(&list.iter().collect::<Vec<_>>())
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
        let tree = tree(&list);
        assert_eq!(tree.roots, [0, 2]);
        assert_eq!(tree.children[0], [1]);
        assert_eq!(tree.children[2], [3]);
    }

    #[test]
    fn codex_runs_of_a_claude_session_bring_their_own_children() {
        let list = [
            orchestrator("boss"),
            orchestrator("other"),
            s(Provider::Codex, "run", Some("boss")),
            s(Provider::Codex, "helper", Some("run")),
            s(Provider::Codex, "helper of helper", Some("helper")),
            s(Provider::Codex, "unlabeled", None),
            s(Provider::Claude, "stray", Some("run")),
        ];
        assert_eq!(
            flatten(&tree(&list)),
            [(0, 0), (2, 1), (3, 2), (4, 3), (1, 0), (5, 0), (6, 0)]
        );
    }

    #[test]
    fn orchestrator_rule_needs_exactly_one() {
        let one = tree(&[
            orchestrator("o"),
            worker("w"),
            s(Provider::Codex, "x", None),
        ]);
        assert_eq!(one.children[0], [1]);
        assert_eq!(one.roots, [0, 2]);
        let two = tree(&[orchestrator("o"), orchestrator("p"), worker("w")]);
        assert_eq!(two.roots, [0, 1, 2]);
    }

    #[test]
    fn missing_parent_is_root() {
        let tree = self::tree(&[s(Provider::Claude, "a", Some("gone"))]);
        assert_eq!(tree.roots, [0]);
    }

    #[test]
    fn root_with_active_child_sorts_first() {
        let at = |secs| Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs));
        let list = [
            Session {
                last_activity: at(5),
                ..s(Provider::Claude, "a", None)
            },
            Session {
                last_activity: at(1),
                ..s(Provider::Claude, "p", None)
            },
            Session {
                last_activity: at(9),
                ..s(Provider::Claude, "c", Some("p"))
            },
            Session {
                last_activity: at(3),
                ..s(Provider::Claude, "d", Some("p"))
            },
        ];
        let refs: Vec<_> = list.iter().collect();
        assert_eq!(order(&refs), [(1, 0), (2, 1), (3, 1), (0, 0)]);
    }

    #[test]
    fn child_waiting_for_its_worker_sorts_by_that_worker() {
        let at = |id, parent, secs| Session {
            last_activity: Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs)),
            ..s(Provider::Claude, id, parent)
        };
        let list = [
            at("lead", None, 1),
            at("finished", Some("lead"), 5),
            at("waiting", Some("lead"), 2),
            at("worker", Some("waiting"), 9),
        ];
        let refs: Vec<_> = list.iter().collect();
        assert_eq!(order(&refs), [(0, 0), (2, 1), (3, 2), (1, 1)]);
    }

    #[test]
    fn cycles_terminate_and_keep_every_node() {
        let tree = self::tree(&[
            s(Provider::Claude, "a", Some("b")),
            s(Provider::Claude, "b", Some("a")),
            s(Provider::Claude, "c", Some("c")),
        ]);
        assert_eq!(flatten(&tree).len(), 3);
        assert!(!tree.roots.is_empty());
    }
}
