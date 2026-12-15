use std::{
    env, fs,
    path::{Path, PathBuf},
};

use eframe::egui::{self, Button, CentralPanel, Label, MenuBar, Panel, RichText};

use super::{App, theme};

const NEW_WINDOW: egui::KeyboardShortcut = egui::KeyboardShortcut::new(
    egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
    egui::Key::N,
);

/// Top-level window: a File menu, the saved workspace list, and at most one open dashboard.
/// Closing a dashboard drops its `App`, which ends its scanner thread on the next send.
pub struct Launcher {
    workspaces: Vec<PathBuf>,
    open: Option<App>,
    error: Option<String>,
    title: String,
}

impl Launcher {
    pub fn new(ctx: &egui::Context, folder: Option<PathBuf>) -> Self {
        theme::apply(ctx);
        let mut launcher = Self {
            workspaces: load(),
            open: None,
            error: None,
            title: String::new(),
        };
        if let Some(folder) = folder {
            launcher.open(folder);
        }
        launcher
    }

    fn open(&mut self, folder: PathBuf) {
        let folder = std::path::absolute(&folder).unwrap_or(folder);
        if !folder.is_dir() {
            self.error = Some(format!("Not a folder: {}", folder.display()));
            return;
        }
        self.remember(folder.clone());
        self.error = None;
        self.open = Some(App::new(folder));
    }

    /// A fresh `App` restarts the scanner from scratch; the old one ends on its next send.
    fn refresh(&mut self) {
        if let Some(app) = &self.open {
            self.open = Some(App::new(app.root.clone()));
        }
    }

    fn remember(&mut self, folder: PathBuf) {
        if !self.workspaces.contains(&folder) {
            self.workspaces.push(folder);
            self.save();
        }
    }

    fn pick(&mut self, open: bool) {
        let Some(folder) = rfd::FileDialog::new()
            .set_can_create_directories(false)
            .pick_folder()
        else {
            return;
        };
        if open {
            self.open(folder);
        } else {
            self.remember(folder);
        }
    }

    /// A separate process with its own scanner, so two windows can watch two workspaces.
    fn new_window(&mut self) {
        let spawned = env::current_exe().and_then(|exe| std::process::Command::new(exe).spawn());
        if let Err(error) = spawned {
            self.error = Some(format!("Could not open a new window: {error}"));
        }
    }

    fn save(&mut self) {
        if let Err(error) = save(&self.workspaces) {
            self.error = Some(format!("Could not save the workspace list: {error}"));
        }
    }

    fn menu(&mut self, ui: &mut egui::Ui) {
        MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                let shortcut = ui.ctx().format_shortcut(&NEW_WINDOW);
                if ui
                    .add(Button::new("New window").shortcut_text(shortcut))
                    .clicked()
                {
                    self.new_window();
                }
                ui.separator();
                if ui.button("Open folder...").clicked() {
                    self.pick(true);
                }
                ui.menu_button("Open recent", |ui| {
                    if self.workspaces.is_empty() {
                        ui.label(RichText::new("No workspaces").weak());
                    }
                    for folder in self.workspaces.clone() {
                        if ui.button(folder.to_string_lossy()).clicked() {
                            self.open(folder);
                        }
                    }
                });
                if ui
                    .add_enabled(
                        self.open.is_some(),
                        Button::new("Refresh workspace").shortcut_text("F5"),
                    )
                    .clicked()
                {
                    self.refresh();
                }
                if ui
                    .add_enabled(self.open.is_some(), Button::new("Close workspace"))
                    .clicked()
                {
                    self.open = None;
                }
                ui.separator();
                if ui.button("Exit").clicked() {
                    ui.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        // A centered 640 pt column reads as a start page, not a stretched form.
        let width = ui.available_width().min(640.0);
        ui.add_space(48.0);
        ui.vertical_centered(|ui| {
            ui.set_max_width(width);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                self.column(ui);
            });
        });
    }

    fn column(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Workspaces").size(theme::TITLE_SIZE));
        ui.add_space(theme::INLINE);
        ui.label(
            RichText::new("Project folders MAX can monitor. Only one is scanned at a time.").weak(),
        );
        ui.add_space(theme::SECTION);
        if let Some(error) = &self.error {
            ui.label(RichText::new(error).color(theme::FAILED));
            ui.add_space(f32::from(theme::PANEL));
        }
        let mut remove = None;
        if self.workspaces.is_empty() {
            ui.label(RichText::new("No workspaces yet").weak());
        } else {
            egui::Frame::new()
                .fill(theme::SURFACE)
                .stroke(theme::OUTLINE)
                .corner_radius(8)
                .inner_margin(theme::INLINE)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (index, folder) in self.workspaces.clone().into_iter().enumerate() {
                        if index > 0 {
                            ui.add_space(2.0);
                        }
                        match workspace_row(ui, &folder) {
                            Some(RowAction::Open) => self.open(folder),
                            Some(RowAction::Remove) => remove = Some(index),
                            None => {}
                        }
                    }
                });
        }
        if let Some(index) = remove {
            self.workspaces.remove(index);
            self.save();
        }
        ui.add_space(theme::SECTION);
        ui.horizontal(|ui| {
            if ui.add(theme::primary("Open folder...")).clicked() {
                self.pick(true);
            }
            if ui.button("Add folder...").clicked() {
                self.pick(false);
            }
        });
        if let Some(path) = list_path() {
            ui.add_space(theme::SECTION);
            ui.label(
                RichText::new(format!("List file: {}", path.display()))
                    .small()
                    .weak(),
            );
        }
    }
}

enum RowAction {
    Open,
    Remove,
}

/// One workspace: folder name over its full path. The row opens it; Remove sits on the right.
fn workspace_row(ui: &mut egui::Ui, folder: &Path) -> Option<RowAction> {
    let missing = !folder.is_dir();
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), 52.0));
    let id = ui.make_persistent_id(("workspace", folder));
    let sense = if missing {
        egui::Sense::hover()
    } else {
        egui::Sense::click()
    };
    let text = folder.to_string_lossy();
    let name = folder
        .file_name()
        .map_or_else(|| text.clone(), |name| name.to_string_lossy());
    let response = ui.interact(rect, id, sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !missing, &name));
    if response.hovered() && !missing {
        ui.painter().rect_filled(rect, theme::RADIUS, theme::HOVER);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            theme::RADIUS,
            egui::Stroke::new(1.0, theme::TEXT_PRIMARY),
            egui::StrokeKind::Inside,
        );
    }
    let remove_rect = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 12.0 - 36.0, rect.center().y),
        egui::vec2(72.0, 28.0),
    );
    let mut inner = rect.shrink2(egui::vec2(12.0, 8.0));
    inner.max.x = remove_rect.left() - 8.0;
    let mut text_ui = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(inner));
    text_ui.spacing_mut().item_spacing.y = 2.0;
    text_ui.style_mut().interaction.selectable_labels = false;
    let title = if missing {
        RichText::new(format!("{name} (missing)")).weak()
    } else {
        RichText::new(&*name)
    };
    text_ui.add(Label::new(title).truncate());
    text_ui.add(Label::new(RichText::new(&*text).monospace().size(12.0).weak()).truncate());
    // Re-register after the labels so the row stays the click target; Remove goes on top.
    let open = ui.interact(rect, id, sense).clicked();
    let removed = ui
        .put(
            remove_rect,
            Button::new(RichText::new("Remove").weak()).frame(false),
        )
        .clicked();
    if removed {
        Some(RowAction::Remove)
    } else if open {
        Some(RowAction::Open)
    } else {
        None
    }
}

impl eframe::App for Launcher {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if let Some(app) = &mut self.open {
            eframe::App::logic(app, ctx, frame);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let title = match &self.open {
            Some(app) => format!("{} - Multi-Agent Explorer", app.folder_name()),
            None => "Multi-Agent Explorer".to_owned(),
        };
        if title != self.title {
            ui.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::F5)) {
            self.refresh();
        }
        if ui.input_mut(|input| input.consume_shortcut(&NEW_WINDOW)) {
            self.new_window();
        }
        Panel::top("menu")
            .frame(
                egui::Frame::new()
                    .fill(theme::BACKGROUND)
                    .inner_margin(egui::Margin::symmetric(theme::ROW, 2)),
            )
            .show(ui, |ui| self.menu(ui));
        match &mut self.open {
            Some(app) => eframe::App::ui(app, ui, frame),
            None => {
                CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::BACKGROUND).inner_margin(24))
                    .show(ui, |ui| self.list(ui));
            }
        }
    }
}

/// The list lives in the OS config dir, never inside a monitored project.
fn list_path() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        env::var_os("HOME").map(|home| Path::new(&home).join("Library/Application Support"))
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".config")))
    };
    base.map(|base| base.join("max").join("workspaces.txt"))
}

fn load() -> Vec<PathBuf> {
    list_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .map(|text| parse(&text))
        .unwrap_or_default()
}

// shortcut: each window keeps its own copy and rewrites the whole file, so with two windows the last writer wins; merge with the file on save if that bites.
fn save(workspaces: &[PathBuf]) -> std::io::Result<()> {
    let path = list_path().ok_or_else(|| std::io::Error::other("no config directory"))?;
    fs::create_dir_all(path.parent().expect("list path has a parent"))?;
    fs::write(path, format(workspaces))
}

fn parse(text: &str) -> Vec<PathBuf> {
    let mut list = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let path = PathBuf::from(line);
        if !list.contains(&path) {
            list.push(path);
        }
    }
    list
}

fn format(workspaces: &[PathBuf]) -> String {
    workspaces
        .iter()
        .map(|path| format!("{}\n", path.to_string_lossy()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_list_round_trips_and_drops_blanks_and_duplicates() {
        let list = parse("C:\\a\n\n  C:\\b  \nC:\\a\n");
        assert_eq!(list, [PathBuf::from("C:\\a"), PathBuf::from("C:\\b")]);
        assert_eq!(parse(&format(&list)), list);
    }
}
