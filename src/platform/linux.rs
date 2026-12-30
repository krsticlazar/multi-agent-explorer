use crate::{claude::LiveRecord, model::ProcState};

mod desktop;
pub use desktop::*;

pub fn process_start(_: &LiveRecord, _: u64) -> Option<ProcState> {
    None
}
