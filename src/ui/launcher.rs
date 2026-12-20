use std::{
    env, fs, io,
    io::Write,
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
        self.open = Some(App::new(folder));
    }

    /// A fresh `App` restarts the scanner from scratch; the old one ends on its next send.
    fn refresh(&mut self) {
        if let Some(app) = &self.open {
            self.open = Some(App::new(app.root.clone()));
        }
    }

    fn remember(&mut self, folder: PathBuf) {
        self.save(folder, true);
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

    fn save(&mut self, folder: PathBuf, add: bool) {
        let result = (|| {
            let path =
                list_path().ok_or_else(|| io::Error::other("no absolute config directory"))?;
            let home = env::home_dir().ok_or_else(|| io::Error::other("unknown home"))?;
            let mut roots = vec![home.join(".claude"), home.join(".codex")];
            roots.extend(crate::claude::claude_home());
            roots.extend(crate::codex::codex_home());
            roots.extend(self.open.iter().map(|app| app.root.clone()));
            save(&path, &roots, &folder, add)
        })();
        match result {
            Ok(list) => {
                self.workspaces = list;
                self.error = None;
            }
            Err(error) => {
                self.error = Some(format!(
                    "Workspace list unchanged: {error}. Retry the edit to save."
                ))
            }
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
            self.save(self.workspaces[index].clone(), false);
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
            .show(ui, |ui| {
                self.menu(ui);
                if self.open.is_some()
                    && let Some(error) = &self.error
                {
                    ui.colored_label(theme::FAILED, error);
                }
            });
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
    base.filter(|p| p.is_absolute())
        .map(|base| base.join("max").join("workspaces.txt"))
}

fn load() -> Vec<PathBuf> {
    list_path()
        .and_then(|p| read_list(&p).ok())
        .unwrap_or_default()
}

fn regular_or_missing(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(m) if m.is_file() && crate::store::entry_metadata(path).is_some() => Ok(()),
        _ => Err(io::Error::other("unsafe list or lock file")),
    }
}

fn read_list(path: &Path) -> io::Result<Vec<PathBuf>> {
    regular_or_missing(path)?;
    match fs::read_to_string(path) {
        Ok(text) => Ok(parse(&text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

// Resolve links even when the final directories do not exist yet. A dangling
// link or inaccessible ancestor is not evidence that a path is safe.
fn resolved(path: &Path) -> io::Result<PathBuf> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(io::Error::other("ambiguous workspace or config path"));
    }
    let mut ancestor = path;
    loop {
        match fs::symlink_metadata(ancestor) {
            Ok(_) => {
                let real = ancestor.canonicalize()?;
                if !real.is_dir() {
                    return Err(io::Error::other("expected directory"));
                }
                return Ok(real.join(path.strip_prefix(ancestor).unwrap()));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                ancestor = ancestor.parent().ok_or(e)?;
            }
            Err(e) => return Err(e),
        }
    }
}

fn save(path: &Path, roots: &[PathBuf], folder: &Path, add: bool) -> io::Result<Vec<PathBuf>> {
    let dir = resolved(
        path.parent()
            .ok_or_else(|| io::Error::other("missing directory"))?,
    )?;
    let key = |p: &Path| -> io::Result<PathBuf> {
        let text = p.to_str().ok_or_else(|| io::Error::other("invalid path"))?;
        Ok(PathBuf::from(text.to_lowercase()))
    };
    let dest = key(&dir)?;
    for root in roots
        .iter()
        .map(PathBuf::as_path)
        .chain(add.then_some(folder))
    {
        if dest.starts_with(key(&resolved(root)?)?) {
            return Err(io::Error::other("config overlaps a protected folder"));
        }
    }
    let path = dir.join("workspaces.txt");
    let lock = dir.join("workspaces.lock");
    regular_or_missing(&path)?;
    regular_or_missing(&lock)?;
    fs::create_dir_all(&dir)?;
    let guard = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock)?;
    guard.lock()?;
    let mut list = read_list(&path)?;
    if add == list.iter().any(|p| p == folder) {
        return Ok(list);
    }
    if add {
        list.push(folder.to_owned());
    } else {
        list.retain(|p| p != folder);
    }
    let tmp = dir.join(format!("workspaces.{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| {
        file.write_all(format(&list).as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result.map(|()| list)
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
    fn protected_paths_and_interleaved_edits() {
        let root = env::temp_dir().join(format!(
            "max-list-{}-{:?}",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
        ));
        let dir = root.join("config/max");
        let path = dir.join("workspaces.txt");
        let a = root.join("a");
        let b = root.join("b");
        assert!(save(&path, &[], &root, true).is_err());
        assert!(save(&path, &[root.join("config")], &a, true).is_err());
        assert!(save(&path, &[PathBuf::from("relative")], &a, true).is_err());
        assert!(save(Path::new("relative/list"), &[], &a, true).is_err());
        assert!(!root.exists());
        save(&path, &[], &a, true).unwrap();
        assert_eq!(save(&path, &[], &b, true).unwrap(), [a.clone(), b.clone()]);
        let tmp = dir.join(format!("workspaces.{}.tmp", std::process::id()));
        fs::write(&tmp, "occupied").unwrap();
        assert!(save(&path, &[], &a, false).is_err());
        assert_eq!(read_list(&path).unwrap(), [a.clone(), b.clone()]);
        fs::remove_file(tmp).unwrap();
        fs::write(&a, "no longer a folder").unwrap();
        save(&path, &[], &a, false).unwrap();
        assert_eq!(save(&path, &[], &b, true).unwrap(), [b]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn concurrent_workspace_edits_preserve_all_changes() {
        let root = env::temp_dir().join(format!(
            "max-concurrent-list-{}-{}",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let dir = root.join("config");
        let path = dir.join("workspaces.txt");
        let kept = root.join("kept");
        let removed: Vec<_> = (0..8).map(|i| root.join(format!("remove-{i}"))).collect();
        let added: Vec<_> = (0..16).map(|i| root.join(format!("add-{i}"))).collect();
        save(&path, &[], &kept, true).unwrap();
        for folder in &removed {
            save(&path, &[], folder, true).unwrap();
        }

        let barrier = std::sync::Barrier::new(removed.len() + added.len());
        let results = std::thread::scope(|scope| {
            let workers: Vec<_> = removed
                .iter()
                .map(|folder| (folder, false))
                .chain(added.iter().map(|folder| (folder, true)))
                .map(|(folder, add)| {
                    let path = &path;
                    let barrier = &barrier;
                    scope.spawn(move || {
                        barrier.wait();
                        save(path, &[], folder, add)
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .collect::<Vec<_>>()
        });
        let content = fs::read_to_string(&path).unwrap();
        let mut actual: Vec<_> = content.lines().map(PathBuf::from).collect();
        actual.sort();
        let mut expected = added;
        expected.push(kept);
        expected.sort();
        let mut files: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        files.sort();
        fs::remove_dir_all(root).unwrap();

        for result in results {
            result.unwrap();
        }
        assert_eq!(actual, expected);
        assert_eq!(files, ["workspaces.lock", "workspaces.txt"]);
    }

    #[test]
    fn workspace_list_round_trips_and_drops_blanks_and_duplicates() {
        let list = parse("C:\\a\n\n  C:\\b  \nC:\\a\n");
        assert_eq!(list, [PathBuf::from("C:\\a"), PathBuf::from("C:\\b")]);
        assert_eq!(parse(&format(&list)), list);
    }
}
