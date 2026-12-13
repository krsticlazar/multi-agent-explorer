use eframe::egui::{self, Color32, CornerRadius, FontId, Margin, Stroke, TextStyle, Visuals};

use crate::model::Status;

pub const BACKGROUND: Color32 = Color32::from_rgb(0x10, 0x12, 0x17);
pub const SURFACE: Color32 = Color32::from_rgb(0x19, 0x1D, 0x26);
pub const HOVER: Color32 = Color32::from_rgb(0x22, 0x29, 0x36);
pub const SELECTED: Color32 = Color32::from_rgb(0x26, 0x30, 0x44);
pub const BORDER: Color32 = Color32::from_rgb(0x34, 0x3D, 0x4E);
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xE9, 0xED, 0xF5);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xAD, 0xB8, 0xCA);
pub const CLAUDE: Color32 = Color32::from_rgb(0xC5, 0x9B, 0xFF);
pub const CODEX: Color32 = Color32::from_rgb(0x83, 0xB6, 0xFF);
pub const RUNNING: Color32 = Color32::from_rgb(0x70, 0xDC, 0x91);
pub const IDLE: Color32 = Color32::from_rgb(0xA7, 0xB2, 0xC4);
pub const COMPLETED: Color32 = Color32::from_rgb(0x68, 0xD5, 0xC0);
pub const WAITING: Color32 = Color32::from_rgb(0xEB, 0xC7, 0x68);
pub const FAILED: Color32 = Color32::from_rgb(0xFF, 0x8B, 0x96);
pub const INTERRUPTED: Color32 = Color32::from_rgb(0xFF, 0xA8, 0x70);
pub const UNKNOWN: Color32 = Color32::from_rgb(0x98, 0xA4, 0xB7);

pub const INLINE: f32 = 4.0;
pub const ROW: i8 = 8;
pub const PANEL: i8 = 12;
pub const SECTION: f32 = 16.0;
pub const TITLE_SIZE: f32 = 18.0;
pub const RADIUS: CornerRadius = CornerRadius::same(4);
pub const OUTLINE: Stroke = Stroke {
    width: 1.0,
    color: BORDER,
};

pub fn status_color(status: Status) -> Color32 {
    match status {
        Status::Running => RUNNING,
        Status::Idle => IDLE,
        Status::Completed => COMPLETED,
        Status::Waiting
        | Status::Question
        | Status::Blocked
        | Status::Partial
        | Status::RateLimited => WAITING,
        Status::Failed => FAILED,
        Status::Interrupted => INTERRUPTED,
        Status::Unknown => UNKNOWN,
    }
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        let mut visuals = Visuals::dark();
        visuals.panel_fill = BACKGROUND;
        visuals.window_fill = SURFACE;
        visuals.extreme_bg_color = BACKGROUND;
        visuals.window_corner_radius = RADIUS;
        visuals.menu_corner_radius = RADIUS;
        visuals.window_stroke = OUTLINE;
        visuals.override_text_color = Some(TEXT_PRIMARY);
        visuals.weak_text_color = Some(TEXT_SECONDARY);
        visuals.warn_fg_color = WAITING;
        visuals.error_fg_color = FAILED;
        visuals.selection.bg_fill = SELECTED;
        visuals.selection.stroke = Stroke::new(1.0, TEXT_PRIMARY);

        for (widget, fill, border) in [
            (&mut visuals.widgets.noninteractive, BACKGROUND, BORDER),
            (&mut visuals.widgets.inactive, SURFACE, BORDER),
            (&mut visuals.widgets.hovered, HOVER, BORDER),
            (&mut visuals.widgets.active, SELECTED, TEXT_PRIMARY),
            (&mut visuals.widgets.open, SELECTED, BORDER),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.bg_stroke = Stroke::new(1.0, border);
            widget.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
            widget.corner_radius = RADIUS;
            widget.expansion = 0.0;
        }

        style.visuals = visuals;
        style.animation_time = 0.0;
        style.spacing.item_spacing = egui::vec2(INLINE, INLINE);
        style.spacing.button_padding = egui::vec2(f32::from(ROW), INLINE);
        style.spacing.window_margin = Margin::same(PANEL);
        style.spacing.menu_margin = Margin::same(PANEL);
        style.text_styles = [
            (TextStyle::Heading, FontId::proportional(14.0)),
            (TextStyle::Body, FontId::proportional(13.0)),
            (TextStyle::Button, FontId::proportional(13.0)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
            (TextStyle::Small, FontId::proportional(12.0)),
        ]
        .into();
    });
}
