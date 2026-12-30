use crate::{claude::LiveRecord, model::ProcState};
use std::{
    ffi::{OsStr, OsString},
    fs,
    path::Path,
};

mod desktop;
pub use desktop::*;

pub fn pid_domain() -> Option<String> {
    // This is Claude's Linux domain: machine ID and the PID namespace visible through procfs.
    let proc_pid = fs::read_link("/proc/self").ok()?;
    if proc_pid.to_str()?.parse::<u32>().ok()? != std::process::id() {
        return None;
    }
    let machine = fs::read_to_string("/etc/machine-id").ok()?;
    let namespace = fs::read_link("/proc/self/ns/pid").ok()?;
    let machine = machine.trim();
    if machine.len() != 32 || !machine.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("linux:{machine}:{}", namespace.to_str()?))
}

#[derive(Debug, PartialEq)]
pub enum ProcessStart {
    Zombie,
    Ticks(u64),
}

pub fn start_ticks(pid: u32) -> Option<ProcessStart> {
    stat_start_ticks(&fs::read(format!("/proc/{pid}/stat")).ok()?)
}

fn stat_start_ticks(stat: &[u8]) -> Option<ProcessStart> {
    // The command name can contain spaces, parentheses, newlines and non-UTF-8 bytes.
    let name_and_fields = stat
        .splitn(2, |&byte| byte == b' ')
        .nth(1)?
        .strip_prefix(b"(")?;
    let end = name_and_fields.iter().rposition(|&byte| byte == b')')?;
    let mut fields = name_and_fields[end + 1..]
        .strip_prefix(b" ")?
        .split(u8::is_ascii_whitespace)
        .filter(|field| !field.is_empty());
    if fields.next()? == b"Z" {
        return Some(ProcessStart::Zombie);
    }
    let ticks = fields.nth(22 - 4)?;
    Some(ProcessStart::Ticks(
        std::str::from_utf8(ticks).ok()?.parse().ok()?,
    ))
}

pub fn process_start(record: &LiveRecord, ticks: Option<u64>) -> Option<ProcState> {
    let recorded: u64 = record.proc_start.as_deref()?.parse().ok()?;
    Some(if recorded == ticks? {
        ProcState::Alive
    } else {
        ProcState::Dead
    })
}

pub fn codex_name(name: &OsStr) -> bool {
    // npm and Node launch the native CLI. Code-mode and sandbox helpers have their own names.
    name.eq_ignore_ascii_case("codex") || name.eq_ignore_ascii_case("codex.exe")
}

pub fn codex_cli(exe: Option<&Path>, args: &[OsString]) -> bool {
    let Some(program) = args.first().map(Path::new) else {
        return false;
    };
    // The native binary can also be invoked with a helper name in argv[0].
    program.file_name().is_some_and(codex_name)
        && !program.ends_with("chatgpt/resources/codex")
        && !exe.is_some_and(|exe| exe.ends_with("chatgpt/resources/codex"))
}

#[test]
fn stat_start_ticks_reads_field_22_after_the_last_parenthesis() {
    let stat =
        b"123 (a )\n\xff (name)) S 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 842091 23";
    assert_eq!(stat_start_ticks(stat), Some(ProcessStart::Ticks(842091)));
    let mut zombie = *stat;
    zombie[stat.iter().position(|&b| b == b'S').unwrap()] = b'Z';
    assert_eq!(stat_start_ticks(&zombie), Some(ProcessStart::Zombie));
    for truncated in [
        b"123 (short) S 4".as_slice(),
        b"123 (name S 4",
        b"123 name) S 4",
    ] {
        assert_eq!(stat_start_ticks(truncated), None);
    }
}
