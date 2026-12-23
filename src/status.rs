use crate::model::{ProcState, Session, Status, TaskState, TurnState};

pub fn display_status(session: &Session) -> Status {
    match (session.proc_state, session.turn_state) {
        (_, TurnState::Failed { rate_limited: true }) => return Status::RateLimited,
        (
            _,
            TurnState::Failed {
                rate_limited: false,
            },
        ) => return Status::Failed,
        (ProcState::Alive, TurnState::Waiting) => return Status::Waiting,
        (ProcState::Alive, TurnState::InProgress) => return Status::Running,
        // A finished child is done with its work even while its lead keeps the process open.
        (ProcState::Alive, TurnState::Done) if session.parent_id.is_none() => return Status::Idle,
        _ => {}
    }

    match session.task_state {
        Some(TaskState::Completed) => Status::Completed,
        Some(TaskState::Partial) => Status::Partial,
        Some(TaskState::Blocked) => Status::Blocked,
        Some(TaskState::Question) => Status::Question,
        Some(TaskState::Failed) => Status::Failed,
        None => match (session.proc_state, session.turn_state) {
            (ProcState::Alive | ProcState::Dead, TurnState::Done) => Status::Completed,
            (_, TurnState::Interrupted) | (ProcState::Dead, TurnState::InProgress) => {
                Status::Interrupted
            }
            _ => Status::Unknown,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Provider;

    fn session() -> Session {
        Session {
            provider: Provider::Codex,
            id: "session".into(),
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
            tokens: Default::default(),
            proc_state: ProcState::Unknown,
            turn_state: TurnState::Unknown,
            task_state: None,
        }
    }

    #[test]
    fn rate_limited_turn_takes_precedence_over_live_process_and_task() {
        let session = Session {
            proc_state: ProcState::Alive,
            turn_state: TurnState::Failed { rate_limited: true },
            task_state: Some(TaskState::Completed),
            ..session()
        };
        assert_eq!(display_status(&session), Status::RateLimited);
    }

    #[test]
    fn failed_turn_takes_precedence_over_task() {
        let session = Session {
            proc_state: ProcState::Dead,
            turn_state: TurnState::Failed {
                rate_limited: false,
            },
            task_state: Some(TaskState::Completed),
            ..session()
        };
        assert_eq!(display_status(&session), Status::Failed);
    }

    #[test]
    fn live_process_with_turn_in_progress_is_running() {
        let session = Session {
            proc_state: ProcState::Alive,
            turn_state: TurnState::InProgress,
            task_state: Some(TaskState::Partial),
            ..session()
        };
        assert_eq!(display_status(&session), Status::Running);
    }

    #[test]
    fn live_process_with_done_turn_is_idle() {
        let session = Session {
            proc_state: ProcState::Alive,
            turn_state: TurnState::Done,
            task_state: Some(TaskState::Completed),
            ..session()
        };
        assert_eq!(display_status(&session), Status::Idle);
    }

    #[test]
    fn live_waiting_process_takes_precedence_over_task() {
        let session = Session {
            proc_state: ProcState::Alive,
            turn_state: TurnState::Waiting,
            task_state: Some(TaskState::Completed),
            ..session()
        };
        assert_eq!(display_status(&session), Status::Waiting);
    }

    #[test]
    fn finished_child_of_a_live_lead_is_completed_unless_its_report_says_otherwise() {
        for (task_state, child) in [
            (None, Status::Completed),
            (Some(TaskState::Completed), Status::Completed),
            (Some(TaskState::Partial), Status::Partial),
            (Some(TaskState::Blocked), Status::Blocked),
            (Some(TaskState::Question), Status::Question),
            (Some(TaskState::Failed), Status::Failed),
        ] {
            let mut session = Session {
                proc_state: ProcState::Alive,
                turn_state: TurnState::Done,
                task_state,
                ..session()
            };
            assert_eq!(display_status(&session), Status::Idle);
            session.parent_id = Some("lead".into());
            assert_eq!(display_status(&session), child);
        }
    }

    #[test]
    fn task_status_takes_precedence_over_interruption_without_a_live_process() {
        for (task_state, status) in [
            (TaskState::Completed, Status::Completed),
            (TaskState::Partial, Status::Partial),
            (TaskState::Blocked, Status::Blocked),
            (TaskState::Question, Status::Question),
            (TaskState::Failed, Status::Failed),
        ] {
            let session = Session {
                turn_state: TurnState::Interrupted,
                task_state: Some(task_state),
                ..session()
            };
            assert_eq!(display_status(&session), status);
        }
    }

    #[test]
    fn uses_task_status_for_live_process_with_unknown_or_interrupted_turn() {
        for turn_state in [TurnState::Unknown, TurnState::Interrupted] {
            let session = Session {
                proc_state: ProcState::Alive,
                turn_state,
                task_state: Some(TaskState::Completed),
                ..session()
            };
            assert_eq!(display_status(&session), Status::Completed);
        }
    }

    #[test]
    fn finished_turn_with_dead_process_completes_unless_a_report_overrides_it() {
        let mut session = Session {
            proc_state: ProcState::Dead,
            turn_state: TurnState::Done,
            ..session()
        };
        assert_eq!(display_status(&session), Status::Completed);
        session.task_state = Some(TaskState::Partial);
        assert_eq!(display_status(&session), Status::Partial);
        session.task_state = None;
        session.proc_state = ProcState::Unknown;
        assert_eq!(display_status(&session), Status::Unknown);
    }

    #[test]
    fn unfinished_turn_requires_known_dead_process_to_be_interrupted() {
        let mut session = Session {
            turn_state: TurnState::InProgress,
            ..session()
        };
        assert_eq!(display_status(&session), Status::Unknown);
        session.proc_state = ProcState::Dead;
        assert_eq!(display_status(&session), Status::Interrupted);
    }

    #[test]
    fn explicit_abort_is_interrupted_regardless_of_process_state() {
        for proc_state in [ProcState::Alive, ProcState::Dead, ProcState::Unknown] {
            let session = Session {
                proc_state,
                turn_state: TurnState::Interrupted,
                ..session()
            };
            assert_eq!(display_status(&session), Status::Interrupted);
        }
    }

    #[test]
    fn missing_status_signals_are_unknown() {
        assert_eq!(display_status(&session()), Status::Unknown);
    }
}
