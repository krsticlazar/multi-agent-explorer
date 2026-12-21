// Screens adopt these in the follow-up screen tasks; remove once all are used.
#![allow(dead_code)]

use std::time::Duration;

use eframe::egui::{self, Id, emath::easing};

pub const HOVER: f32 = 0.14;
pub const PRESS: f32 = 0.08;
pub const SELECT: f32 = 0.18;
pub const TAB: f32 = 0.22;
pub const PANEL: f32 = 0.24;
pub const POPUP: f32 = 0.16;
/// Seconds for one breath of a Running lamp.
pub const PULSE_PERIOD: f32 = 2.0;

pub fn hover(ctx: &egui::Context, id: Id, on: bool) -> f32 {
    ctx.animate_bool_with_time_and_easing(id, on, HOVER, easing::cubic_out)
}

pub fn press(ctx: &egui::Context, id: Id, on: bool) -> f32 {
    ctx.animate_bool_with_time_and_easing(id, on, PRESS, easing::linear)
}

pub fn select(ctx: &egui::Context, id: Id, on: bool) -> f32 {
    ctx.animate_bool_with_time_and_easing(id, on, SELECT, easing::cubic_out)
}

/// Linear glide towards `target` over `secs`.
pub fn value(ctx: &egui::Context, id: Id, target: f32, secs: f32) -> f32 {
    ctx.animate_value_with_time(id, target, secs)
}

/// Opacity 0..1 that restarts at 0 whenever `key` changes.
pub fn fade(ctx: &egui::Context, id: Id, key: u64) -> f32 {
    let now = ctx.input(|i| i.time);
    let (seen, start) = ctx
        .data_mut(|d| d.get_temp::<(u64, f64)>(id))
        .filter(|(seen, _)| *seen == key)
        .unwrap_or((key, now));
    ctx.data_mut(|d| d.insert_temp(id, (seen, start)));
    let t = ((now - start) as f32 / PANEL).clamp(0.0, 1.0);
    if t < 1.0 {
        ctx.request_repaint();
    }
    easing::cubic_out(t)
}

/// Breathing 0..1. Call only while a Running lamp is painted: it keeps repainting at ~15 fps.
pub fn pulse(ctx: &egui::Context) -> f32 {
    ctx.request_repaint_after(Duration::from_millis(66));
    let phase = ctx.input(|i| i.time) as f32 / PULSE_PERIOD;
    0.5 - 0.5 * (phase * std::f32::consts::TAU).cos()
}
