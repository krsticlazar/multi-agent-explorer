//! The pages behind the menu bar: short built-in texts about MAX, all in one modal.

use eframe::egui::{self, Align, Layout, RichText};

use super::{explorer, icons, theme, widgets};

const MASKL: &str = "https://github.com/krsticlazar/multi-agent-session-kleaner/releases";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Delete,
}

impl Page {
    pub fn title(self) -> &'static str {
        match self {
            Self::Delete => "Want to delete sessions?",
        }
    }

    fn body(self, ui: &mut egui::Ui) {
        match self {
            Self::Delete => text(
                ui,
                "MAX only reads. To archive or permanently delete Codex and Claude Code sessions, try MASKL.",
            ),
        }
    }

    /// The page's link button: label and address. Opened only on click.
    fn link(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Delete => Some(("Get MASKL", MASKL)),
        }
    }
}

fn text(ui: &mut egui::Ui, value: &str) {
    ui.label(RichText::new(value).color(theme::TEXT_SECONDARY));
}

/// Shows the open page; Close, Esc and a click outside set it to `None`.
pub fn dialog(ctx: &egui::Context, open: &mut Option<Page>) {
    let Some(page) = *open else {
        return;
    };
    let mut close = false;
    let out = egui::Modal::new(egui::Id::unique("docs-dialog"))
        .frame(widgets::dialog_frame())
        .show(ctx, |ui| {
            ui.set_width(520.0);
            ui.spacing_mut().item_spacing.y = theme::S2;
            let icon = match page {
                Page::Delete => icons::TRASH,
            };
            widgets::dialog_title(ui, icon, theme::ACCENT, page.title());
            ui.add_space(theme::S2);
            page.body(ui);
            ui.add_space(theme::S3);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some((label, url)) = page.link()
                        && widgets::primary_button(ui, Some(icons::EXTERNAL_LINK), label).clicked()
                    {
                        explorer::open_url(url);
                    }
                    close = widgets::button(ui, None, "Close").clicked();
                });
            });
        });
    if close || out.should_close() {
        *open = None;
    }
}
