use eframe::egui::{
    self, Color32, CornerRadius, FontId, Margin, Shadow, Stroke, TextStyle, Visuals,
};

use crate::model::Status;

// Graphite ramp: the chrome stays neutral so the status lamps carry the color.
pub const BACKGROUND: Color32 = Color32::from_rgb(0x14, 0x15, 0x18);
pub const SURFACE: Color32 = Color32::from_rgb(0x1A, 0x1B, 0x1F);
pub const HOVER: Color32 = Color32::from_rgb(0x22, 0x23, 0x28);
pub const SELECTED: Color32 = Color32::from_rgb(0x2A, 0x2B, 0x31);
pub const BORDER: Color32 = Color32::from_rgb(0x2F, 0x30, 0x36);
pub const LINE: Color32 = Color32::from_rgb(0x4A, 0x4C, 0x53);
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xE8, 0xE8, 0xEB);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xA4, 0xA6, 0xAD);
pub const RUNNING: Color32 = Color32::from_rgb(0x6F, 0xD0, 0x8C);
pub const COMPLETED: Color32 = Color32::from_rgb(0x6C, 0xC9, 0xB9);
pub const WAITING: Color32 = Color32::from_rgb(0xE3, 0xC2, 0x6D);
pub const FAILED: Color32 = Color32::from_rgb(0xF2, 0x87, 0x8F);
pub const INTERRUPTED: Color32 = Color32::from_rgb(0xF0, 0xA1, 0x74);
pub const UNKNOWN: Color32 = Color32::from_rgb(0x9C, 0x9E, 0xA5);

pub const INLINE: f32 = 4.0;
pub const ROW: i8 = 8;
pub const PANEL: i8 = 16;
pub const SECTION: f32 = 24.0;
pub const TITLE_SIZE: f32 = 20.0;
pub const RADIUS: CornerRadius = CornerRadius::same(6);
pub const OUTLINE: Stroke = Stroke {
    width: 1.0,
    color: BORDER,
};

pub fn status_color(status: Status) -> Color32 {
    match status {
        Status::Running => RUNNING,
        Status::Idle => TEXT_SECONDARY,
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

/// Selected rows and cards: one surface step plus a 2 pt off-white bar on the left edge.
pub fn paint_selection(painter: &egui::Painter, rect: egui::Rect) {
    painter.rect_filled(rect, RADIUS, SELECTED);
    painter.rect_filled(
        egui::Rect::from_min_size(
            rect.min + egui::vec2(0.0, 8.0),
            egui::vec2(2.0, rect.height() - 16.0),
        ),
        CornerRadius::same(1),
        TEXT_PRIMARY,
    );
}

/// The one filled button: off-white with dark text, for the main action of a screen.
pub fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).color(BACKGROUND))
        .fill(TEXT_PRIMARY)
        .stroke(Stroke::NONE)
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        let mut visuals = Visuals::dark();
        visuals.panel_fill = BACKGROUND;
        visuals.window_fill = SURFACE;
        visuals.extreme_bg_color = BACKGROUND;
        visuals.faint_bg_color = SURFACE;
        visuals.window_corner_radius = CornerRadius::same(8);
        visuals.menu_corner_radius = CornerRadius::same(8);
        visuals.window_stroke = OUTLINE;
        let shadow = Shadow {
            offset: [0, 4],
            blur: 12,
            spread: 0,
            color: Color32::from_black_alpha(96),
        };
        visuals.window_shadow = shadow;
        visuals.popup_shadow = shadow;
        visuals.override_text_color = Some(TEXT_PRIMARY);
        visuals.weak_text_color = Some(TEXT_SECONDARY);
        visuals.warn_fg_color = WAITING;
        visuals.error_fg_color = FAILED;
        visuals.selection.bg_fill = SELECTED;
        visuals.selection.stroke = Stroke::new(1.0, TEXT_PRIMARY);

        for (widget, fill, border) in [
            (&mut visuals.widgets.noninteractive, BACKGROUND, BORDER),
            (&mut visuals.widgets.inactive, SURFACE, BORDER),
            (&mut visuals.widgets.hovered, HOVER, LINE),
            (&mut visuals.widgets.active, SELECTED, TEXT_SECONDARY),
            (&mut visuals.widgets.open, SELECTED, LINE),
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
        style.spacing.item_spacing = egui::vec2(8.0, INLINE);
        style.spacing.button_padding = egui::vec2(12.0, INLINE);
        style.spacing.interact_size.y = 28.0;
        style.spacing.window_margin = Margin::same(12);
        style.spacing.menu_margin = Margin::same(ROW);
        style.text_styles = [
            (TextStyle::Heading, FontId::proportional(15.0)),
            (TextStyle::Body, FontId::proportional(14.0)),
            (TextStyle::Button, FontId::proportional(14.0)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
            (TextStyle::Small, FontId::proportional(12.0)),
        ]
        .into();
    });
}
