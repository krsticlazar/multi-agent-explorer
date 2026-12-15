use std::{
    env, fs,
    path::{Path, PathBuf},
};

use eframe::egui::{self, Button, CentralPanel, Label, MenuBar, Panel, RichText};

use super::{App, theme};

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

    fn save(&mut self) {
        if let Err(error) = save(&self.workspaces) {
            self.error = Some(format!("Could not save the workspace list: {error}"));
        }
    }

    fn menu(&mut self, ui: &mut egui::Ui) {
        MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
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
        ui.heading("Workspaces");
        ui.label(
            RichText::new("Project folders MAX can monitor. Only one is scanned at a time.").weak(),
        );
        ui.add_space(theme::SECTION);
        if let Some(error) = &self.error {
            ui.label(RichText::new(error).color(theme::FAILED));
            ui.add_space(theme::SECTION);
        }
        let mut remove = None;
        for (index, folder) in self.workspaces.clone().into_iter().enumerate() {
            ui.horizontal(|ui| {
                let missing = !folder.is_dir();
                if ui.add_enabled(!missing, Button::new("Open")).clicked() {
                    self.open(folder.clone());
                }
                if ui.button("Remove").clicked() {
                    remove = Some(index);
                }
                let text = folder.to_string_lossy();
                ui.add(Label::new(if missing {
                    RichText::new(format!("{text} (missing)")).weak()
                } else {
                    RichText::new(text)
                }));
            });
        }
        if let Some(index) = remove {
            self.workspaces.remove(index);
            self.save();
        }
        if self.workspaces.is_empty() {
            ui.label(RichText::new("No workspaces yet.").weak());
        }
        ui.add_space(theme::SECTION);
        ui.horizontal(|ui| {
            if ui.button("Open folder...").clicked() {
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
        Panel::top("menu")
            .frame(egui::Frame::new().fill(theme::SURFACE).inner_margin(2.0))
            .show(ui, |ui| self.menu(ui));
        match &mut self.open {
            Some(app) => eframe::App::ui(app, ui, frame),
            None => {
                CentralPanel::default()
                    .frame(
                        egui::Frame::new()
                            .fill(theme::BACKGROUND)
                            .inner_margin(theme::PANEL),
                    )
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
