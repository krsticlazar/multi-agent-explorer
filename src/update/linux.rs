//! Linux installation stays disabled until Linux release assets are supported.
use super::{Endpoints, Progress, Release};
use std::path::Path;

pub(super) fn install_at(
    _: &Endpoints,
    _: &Release,
    _: Option<&Path>,
    _: &dyn Fn(Progress),
) -> Result<(), String> {
    Err("Automatic updates are available on Windows only.".to_owned())
}
