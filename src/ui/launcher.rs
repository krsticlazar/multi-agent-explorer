use std::{
    collections::HashMap,
    env, fs, io,
    io::Write,
    path::{Path, PathBuf},
    sync::mpsc,
};

use eframe::egui::{self, Align, Button, CentralPanel, Label, Layout, MenuBar, Panel, RichText};

use super::{
    App,
    docs::{self, Page},
    fonts, icons, theme,
    update::Updater,
    widgets,
};

const NEW_WINDOW: egui::KeyboardShortcut = egui::KeyboardShortcut::new(
    egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
    egui::Key::N,
);

/// The rows area never gets lower than this: one row and half of the next, so it reads as a
/// list. A window too low for that scrolls the whole start page.
const MIN_ROWS_HEIGHT: f32 = 80.0;

#[cfg(target_os = "linux")]
type PickResult = Result<Option<PathBuf>, &'static str>;

#[cfg(target_os = "linux")]
fn linux_pick_result(folder: Option<PathBuf>) -> PickResult {
    // rfd returns None for both cancellation and failure of both backends.
    let mut portal_probed = false;
    let mut works = |program: &str, args: &[&str]| {
        let Ok(out) = std::process::Command::new(program).args(args).output() else {
            return false;
        };
        portal_probed |= program != "zenity";
        out.status.success()
    };
    if folder.is_some()
        || works("zenity", &["--version"])
        || works(
            "gdbus",
            &[
                "call",
                "--session",
                "--timeout",
                "3",
                "--dest",
                "org.freedesktop.portal.Desktop",
                "--object-path",
                "/org/freedesktop/portal/desktop",
                "--method",
                "org.freedesktop.DBus.Properties.Get",
                "org.freedesktop.portal.FileChooser",
                "version",
            ],
        )
        || works(
            "busctl",
            &[
                "--user",
                "--timeout=3s",
                "get-property",
                "org.freedesktop.portal.Desktop",
                "/org/freedesktop/portal/desktop",
                "org.freedesktop.portal.FileChooser",
                "version",
            ],
        )
        // A minimal desktop can have a working portal without either probe tool.
        // With a session bus and no way to query it, allow a silent cancellation.
        || (!portal_probed
            && (env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some_and(|s| !s.is_empty())
                || env::var_os("XDG_RUNTIME_DIR").is_some_and(|dir| Path::new(&dir).join("bus").exists())))
    {
        Ok(folder)
    } else {
        Err(
            "Could not open the folder picker. Install Zenity or enable the desktop portal file chooser.",
        )
    }
}

/// Top-level window: the menu bar, the saved workspace list, and at most one open dashboard.
/// Closing a dashboard drops its `App`, which ends its scanner thread on the next send.
pub struct Launcher {
    ctx: egui::Context,
    workspaces: Vec<PathBuf>,
    /// Whether a saved folder exists, as far as the background checks have answered.
    /// With the number of the check that said so.
    exists: HashMap<PathBuf, (bool, u64)>,
    /// The number of the latest check; a slow older one must not overwrite a newer answer.
    check_count: u64,
    check_sender: mpsc::Sender<(PathBuf, bool, u64)>,
    checks: mpsc::Receiver<(PathBuf, bool, u64)>,
    open: Option<App>,
    error: Option<String>,
    #[cfg(target_os = "linux")]
    folder_picker: Option<mpsc::Receiver<(bool, PickResult)>>,
    title: String,
    icon: Option<egui::TextureHandle>,
    /// OS backdrop (Mica) shows through the translucent canvas.
    glass: bool,
    update: Updater,
    /// The page shown over the window.
    page: Option<Page>,
    /// What `main` wants done once, after the first frame was painted; `None` in tests.
    pub after_first_frame: Option<fn()>,
    /// The frame number of the first `ui` call.
    first_frame: Option<u64>,
}

impl Launcher {
    /// `check_updates` starts the one startup update check (off right after a self-update restart).
    pub fn new(
        ctx: &egui::Context,
        folder: Option<PathBuf>,
        glass: bool,
        check_updates: bool,
    ) -> Self {
        theme::apply(ctx);
        // Keep the native title bar dark whatever the OS theme is.
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
        let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon.png"))
            .ok()
            .map(|data| {
                let size = [data.width as usize, data.height as usize];
                ctx.load_texture(
                    "app-icon",
                    egui::ColorImage::from_rgba_unmultiplied(size, &data.rgba),
                    egui::TextureOptions::LINEAR,
                )
            });
        let (check_sender, checks) = mpsc::channel();
        let mut launcher = Self {
            ctx: ctx.clone(),
            // Tests must not read the real list or check its folders.
            workspaces: if cfg!(test) { Vec::new() } else { load() },
            exists: HashMap::new(),
            check_count: 0,
            check_sender,
            checks,
            open: None,
            error: None,
            #[cfg(target_os = "linux")]
            folder_picker: None,
            title: String::new(),
            icon,
            glass,
            update: Updater::new(ctx, check_updates),
            page: None,
            after_first_frame: None,
            first_frame: None,
        };
        launcher.check_folders();
        if let Some(folder) = folder {
            launcher.open(folder);
        }
        launcher
    }

    fn open(&mut self, folder: PathBuf) {
        let folder = std::path::absolute(&folder).unwrap_or(folder);
        if self.workspaces.contains(&folder) {
            // Not touched here: an unreachable network folder blocks for seconds; the scan reports it.
            self.error = None;
        } else {
            if !folder.is_dir() {
                self.error = Some(format!("Not a folder: {}", folder.display()));
                return;
            }
            self.found(folder.clone());
            self.remember(folder.clone());
        }
        self.open = Some(App::new(&self.ctx, folder));
    }

    /// It is there now, whatever a check that was already started still says.
    fn found(&mut self, folder: PathBuf) {
        self.exists.insert(folder, (true, self.check_count));
    }

    /// A fresh `App` restarts the scanner from scratch; the old one ends on its next send.
    /// Only what the user chose to look at carries over.
    fn refresh(&mut self) {
        if let Some(old) = self.open.take() {
            let mut app = App::new(&self.ctx, old.root);
            // Kept while the session is not listed: nothing clears it before the first scan.
            app.selected = old.selected;
            app.tab = old.tab;
            app.filters = old.filters;
            // The cached rows index the old sessions.
            app.filters.invalidate();
            self.open = Some(app);
        }
    }

    /// Checks every saved folder off the UI thread, each on its own thread: an unreachable
    /// network path can block for many seconds, and must not hold back the others.
    fn check_folders(&mut self) {
        self.check_count += 1;
        let number = self.check_count;
        for folder in self.workspaces.clone() {
            let (results, ctx) = (self.check_sender.clone(), self.ctx.clone());
            // A thread that cannot start leaves the row as it was.
            let _ = std::thread::Builder::new().spawn(move || {
                let exists = folder.is_dir();
                if results.send((folder, exists, number)).is_ok() {
                    ctx.request_repaint();
                }
            });
        }
    }

    fn receive_checks(&mut self) {
        for (folder, exists, number) in self.checks.try_iter() {
            let newest = self.exists.get(&folder).is_none_or(|last| number > last.1);
            if newest && self.workspaces.contains(&folder) {
                self.exists.insert(folder, (exists, number));
            }
        }
    }

    fn remember(&mut self, folder: PathBuf) {
        self.save(folder, true);
    }

    fn pick(&mut self, open: bool) {
        let pick_folder = || {
            rfd::FileDialog::new()
                .set_can_create_directories(false)
                .pick_folder()
        };
        #[cfg(target_os = "linux")]
        self.start_pick(open, move || linux_pick_result(pick_folder()));
        #[cfg(not(target_os = "linux"))]
        self.finish_pick(open, pick_folder());
    }

    #[cfg(target_os = "linux")]
    fn start_pick(
        &mut self,
        open: bool,
        pick_folder: impl FnOnce() -> PickResult + Send + 'static,
    ) {
        if self.folder_picker.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let ctx = self.ctx.clone();
        match std::thread::Builder::new().spawn(move || {
            if sender.send((open, pick_folder())).is_ok() {
                ctx.request_repaint();
            }
        }) {
            Ok(_) => self.folder_picker = Some(receiver),
            Err(error) => self.error = Some(format!("Could not open the folder picker. {error}")),
        }
    }

    #[cfg(target_os = "linux")]
    fn receive_pick(&mut self) {
        let Some(picker) = &self.folder_picker else {
            return;
        };
        match picker.try_recv() {
            Ok((open, folder)) => {
                self.folder_picker = None;
                match folder {
                    Ok(folder) => self.finish_pick(open, folder),
                    Err(message) => self.error = Some(message.into()),
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.folder_picker = None;
                self.error = Some("Could not open the folder picker. Try again.".into());
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    fn picking_folder(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.folder_picker.is_some()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    fn finish_pick(&mut self, open: bool, folder: Option<PathBuf>) {
        if let Some(folder) = folder {
            if open {
                self.open(folder);
            } else {
                self.remember(folder);
            }
        }
    }

    /// A separate process with its own scanner, so two windows can watch two workspaces.
    fn new_window(&mut self) {
        let spawned = crate::update::current_exe().and_then(|exe| {
            let mut command = std::process::Command::new(exe);
            #[cfg(target_os = "linux")]
            {
                // Start the waiter first so every launched child can be reaped off the UI thread.
                let (sender, receiver) = mpsc::channel::<std::process::Child>();
                std::thread::Builder::new().spawn(move || {
                    if let Ok(mut child) = receiver.recv() {
                        let _ = child.wait();
                    }
                })?;
                sender.send(command.spawn()?).map_err(io::Error::other)
            }
            #[cfg(not(target_os = "linux"))]
            command.spawn().map(|_| ())
        });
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
                self.exists
                    .retain(|folder, _| self.workspaces.contains(folder));
                self.error = None;
                self.check_folders();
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
            // Room around the words, so the hover background is not cramped; less between them.
            ui.spacing_mut().button_padding.x = theme::S2;
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.menu_button("File", |ui| {
                let shortcut = ui.ctx().format_shortcut(&NEW_WINDOW);
                if ui
                    .add(Button::new("New window").shortcut_text(shortcut))
                    .clicked()
                {
                    self.new_window();
                }
                ui.separator();
                if ui
                    .add_enabled(!self.picking_folder(), Button::new("Open folder..."))
                    .clicked()
                {
                    self.pick(true);
                }
                ui.menu_button("Open recent", |ui| self.recent(ui));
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
                    self.check_folders();
                }
                ui.separator();
                if ui.button("Exit").clicked() {
                    ui.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("Documentation", |ui| docs::menu(ui, &mut self.page));
            if ui.button(Page::Delete.title()).clicked() {
                self.page = Some(Page::Delete);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.update.indicator(ui)
            });
        });
    }

    /// The entries of File > Open recent. A submenu does not scroll by itself.
    fn recent(&mut self, ui: &mut egui::Ui) {
        if self.workspaces.is_empty() {
            ui.label(RichText::new("No workspaces").weak());
        }
        // Room for the menu's own margins, so that the last entry stays in the window.
        let height = ui.ctx().content_rect().height() - 2.0 * theme::S6;
        ui.spacing_mut().scroll.dormant_handle_opacity = 0.35;
        egui::ScrollArea::vertical()
            .max_height(height)
            .show(ui, |ui| {
                for folder in self.workspaces.clone() {
                    let button = ui.button(folder.to_string_lossy());
                    if button.gained_focus() {
                        button.scroll_to_me(None);
                    }
                    if button.clicked() {
                        self.open(folder);
                    }
                }
            });
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        self.receive_checks();
        ui.spacing_mut().scroll.dormant_handle_opacity = 0.35;
        egui::ScrollArea::vertical()
            .id_salt("start_scroll")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                // A centered 600 pt column reads as a start page, not a stretched form.
                let width = ui.available_width().min(600.0);
                ui.add_space(theme::S6);
                ui.vertical_centered(|ui| {
                    ui.set_max_width(width);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        self.column(ui);
                    });
                });
            });
    }

    fn column(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::S3;
            if let Some(icon) = &self.icon {
                ui.add(egui::Image::new(icon).fit_to_exact_size(egui::Vec2::splat(40.0)));
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = theme::S1;
                ui.label(
                    RichText::new("Workspaces")
                        .font(fonts::semibold(theme::TITLE))
                        .color(theme::TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new(
                        "Project folders MAX can monitor. Only one is scanned at a time.",
                    )
                    .color(theme::TEXT_SECONDARY),
                );
            });
        });
        ui.add_space(theme::S6);
        if let Some(error) = &self.error {
            // Top-aligned, so the icon stays at the first line of a wrapped error.
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = theme::S2;
                ui.label(
                    RichText::new(icons::ALERT)
                        .font(fonts::icon(theme::BODY))
                        .color(theme::FAILED),
                );
                ui.add(Label::new(RichText::new(error).color(theme::FAILED)).wrap());
            });
            ui.add_space(theme::S4);
        }
        let mut remove = None;
        if self.workspaces.is_empty() {
            widgets::empty_state(
                ui,
                icons::FOLDER,
                "No workspaces yet",
                Some("Open a project folder to start monitoring it."),
            );
        } else {
            // Only the rows scroll, so leave room for the buttons and the path below the card.
            let below = 2.0 * theme::S6
                + theme::CONTROL_HEIGHT
                + ui.text_style_height(&egui::TextStyle::Small)
                + 3.0 * ui.spacing().item_spacing.y;
            let mut focused_row = false;
            let card = widgets::glass(ui, egui::Margin::same(theme::M2), |ui| {
                // Show the bar without hovering, as the sign that there are more rows.
                ui.spacing_mut().scroll.dormant_handle_opacity = 0.35;
                egui::ScrollArea::vertical()
                    .id_salt("workspaces_scroll")
                    .auto_shrink([false, true])
                    .max_height(ui.available_height() - f32::from(theme::M2) - below)
                    .min_scrolled_height(MIN_ROWS_HEIGHT)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for (index, folder) in self.workspaces.clone().into_iter().enumerate() {
                            let missing = self.exists.get(&folder).is_some_and(|check| !check.0);
                            match workspace_row(ui, &folder, missing) {
                                Some(RowAction::Open) => self.open(folder),
                                Some(RowAction::Remove) => remove = Some(index),
                                Some(RowAction::Focus) => focused_row = true,
                                None => {}
                            }
                        }
                    });
            });
            // The rows scroll to the focused row; this brings the card itself into view.
            if focused_row {
                card.response.scroll_to_me(None);
            }
        }
        if let Some(index) = remove {
            self.save(self.workspaces[index].clone(), false);
        }
        ui.add_space(theme::S6);
        ui.horizontal(|ui| {
            if self.picking_folder() {
                ui.disable();
            }
            let open = widgets::primary_button(ui, Some(icons::FOLDER_OPEN), "Open folder...");
            let add = widgets::button(ui, Some(icons::FOLDER_PLUS), "Add folder...");
            // Tab can reach a button that is scrolled out of view.
            for button in [&open, &add] {
                if button.gained_focus() {
                    button.scroll_to_me(None);
                }
            }
            if open.clicked() {
                self.pick(true);
            }
            if add.clicked() {
                self.pick(false);
            }
        });
        if let Some(path) = list_path() {
            ui.add_space(theme::S6);
            let text = RichText::new(format!("List file: {}", path.display()));
            ui.add(Label::new(text.small().color(theme::TEXT_TERTIARY)).truncate());
        }
    }
}

enum RowAction {
    Open,
    Remove,
    Focus,
}

/// One workspace: folder name over its full path. The row opens it; Remove sits on the right.
fn workspace_row(ui: &mut egui::Ui, folder: &Path, missing: bool) -> Option<RowAction> {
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
    let hovered = response.hovered() && !missing;
    widgets::row_background(ui, rect, id, hovered, false, response.has_focus());
    let remove_rect = egui::Rect::from_center_size(
        egui::pos2(rect.right() - theme::S2 - 40.0, rect.center().y),
        egui::vec2(80.0, 24.0),
    );
    ui.painter().text(
        egui::pos2(rect.left() + theme::S4 + 8.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        icons::FOLDER,
        fonts::icon(16.0),
        theme::TEXT_TERTIARY,
    );
    let mut inner = rect.shrink2(egui::vec2(0.0, 8.0));
    inner.min.x = rect.left() + theme::S4 + 28.0;
    inner.max.x = remove_rect.left() - theme::S2;
    let mut text_ui = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(inner));
    text_ui.spacing_mut().item_spacing.y = 2.0;
    text_ui.style_mut().interaction.selectable_labels = false;
    let title = if missing {
        RichText::new(format!("{name} (missing)")).color(theme::TEXT_SECONDARY)
    } else {
        RichText::new(&*name).color(theme::TEXT_PRIMARY)
    };
    text_ui.add(Label::new(title.font(fonts::semibold(theme::BODY))).truncate());
    text_ui.add(
        Label::new(
            RichText::new(&*text)
                .monospace()
                .color(theme::TEXT_TERTIARY),
        )
        .truncate(),
    );
    // Re-register after the labels so the row stays the click target; Remove goes on top.
    let open = ui.interact(rect, id, sense).clicked();
    // A child, not a scope: a scope would move the cursor up to the button and overlap the next row.
    let mut remove_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt((id, "remove"))
            .max_rect(remove_rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    let remove = widgets::ghost_button(&mut remove_ui, Some(icons::TRASH), "Remove");
    // Tab can reach a row that is scrolled out of view.
    let focused = response.gained_focus() || remove.gained_focus();
    if focused {
        ui.scroll_to_rect(rect, None);
    }
    if remove.clicked() {
        Some(RowAction::Remove)
    } else if open {
        Some(RowAction::Open)
    } else if focused {
        Some(RowAction::Focus)
    } else {
        None
    }
}

impl eframe::App for Launcher {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.glass {
            [0.0; 4]
        } else {
            theme::CANVAS.to_normalized_gamma_f32()
        }
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        #[cfg(target_os = "linux")]
        self.receive_pick();
        // eframe paints a frame after `ui` returns, so a higher frame number means it is on screen.
        // A pass number would not do: a discarded pass repeats `logic` before anything is painted.
        if self
            .first_frame
            .is_some_and(|first| ctx.cumulative_frame_nr() > first)
            && let Some(confirm) = self.after_first_frame.take()
        {
            confirm();
        }
        self.update.poll(ctx);
        if let Some(app) = &mut self.open {
            eframe::App::logic(app, ctx, frame);
        }
        // Here and not in `ui`, which a minimized window never runs.
        let title = match &self.open {
            Some(app) => {
                let count = match app.attention() {
                    0 => String::new(),
                    count => format!("({count}) "),
                };
                format!("{count}{} - Multi-Agent Explorer", app.folder_name())
            }
            None => "Multi-Agent Explorer".to_owned(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.first_frame.is_none() {
            self.first_frame = Some(ctx.cumulative_frame_nr());
            // `logic` must run again soon, also without any input.
            ctx.request_repaint();
        }
        widgets::paint_backdrop(
            &ctx.layer_painter(egui::LayerId::background()),
            ctx.content_rect(),
            self.glass,
        );
        // A held key repeats: without this it restarts the scanner, or starts MAX, over and over.
        ui.input_mut(|input| {
            input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::F5 | egui::Key::N,
                        repeat: true,
                        ..
                    }
                )
            })
        });
        if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::F5)) {
            self.refresh();
        }
        if ui.input_mut(|input| input.consume_shortcut(&NEW_WINDOW)) {
            self.new_window();
        }
        let menu = Panel::top("menu")
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(theme::M2, 2)))
            .show(ui, |ui| {
                self.menu(ui);
                #[cfg(target_os = "linux")]
                if self.picking_folder() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Waiting for the folder picker…");
                    });
                }
                if self.open.is_some()
                    && let Some(error) = &self.error
                {
                    ui.colored_label(theme::FAILED, error);
                }
            });
        let bar = menu.response.rect;
        ui.painter().hline(
            bar.x_range(),
            bar.bottom(),
            egui::Stroke::new(1.0, theme::GLASS_STROKE),
        );
        match &mut self.open {
            Some(app) => eframe::App::ui(app, ui, frame),
            None => {
                CentralPanel::default()
                    .frame(egui::Frame::NONE.inner_margin(theme::M4))
                    .show(ui, |ui| self.list(ui));
            }
        }
        let reopen = self.open.as_ref().map(|app| app.root.as_path());
        self.update.dialog(&ctx, reopen);
        docs::dialog(&ctx, &mut self.page);
    }
}

/// The list lives in the OS config dir, never inside a monitored project.
fn list_path() -> Option<PathBuf> {
    let base = crate::platform::config_dir();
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

    #[cfg(target_os = "linux")]
    #[test]
    fn folder_picker_runs_off_thread_and_cancels_without_changing_the_workspace() {
        use std::{
            thread,
            time::{Duration, Instant},
        };

        let mut launcher = Launcher::new(&egui::Context::default(), None, false, false);
        let ui_thread = thread::current().id();
        let (started, running) = mpsc::channel();
        let (cancel, dismiss) = mpsc::channel();
        let timeout = Duration::from_secs(5);
        launcher.start_pick(true, move || {
            started.send(thread::current().id()).unwrap();
            dismiss.recv_timeout(timeout).unwrap();
            Ok(None)
        });
        assert_ne!(running.recv_timeout(timeout).unwrap(), ui_thread);
        launcher.receive_pick();
        assert!(launcher.picking_folder());
        launcher.start_pick(false, || panic!("a second picker should not start"));

        cancel.send(()).unwrap();
        let deadline = Instant::now() + timeout;
        while launcher.picking_folder() {
            assert!(Instant::now() < deadline, "folder picker never finished");
            launcher.receive_pick();
            thread::sleep(Duration::from_millis(1));
        }
        assert!(launcher.open.is_none());
        assert!(launcher.workspaces.is_empty());
        assert!(launcher.error.is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn lost_folder_picker_reports_an_error_and_can_be_retried() {
        let mut launcher = Launcher::new(&egui::Context::default(), None, false, false);
        let (sender, receiver) = mpsc::channel();
        launcher.folder_picker = Some(receiver);
        drop(sender);
        launcher.receive_pick();
        assert!(!launcher.picking_folder());
        assert_eq!(
            launcher.error.as_deref(),
            Some("Could not open the folder picker. Try again.")
        );
    }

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
    fn workspace_rows_do_not_overlap() {
        egui::__run_test_ui(|ui| {
            theme::apply(ui.ctx());
            ui.spacing_mut().item_spacing.y = 2.0;
            let top = ui.cursor().top();
            for name in ["one", "two", "three"] {
                workspace_row(ui, Path::new(name), false);
            }
            assert_eq!(ui.cursor().top() - top, 3.0 * (52.0 + 2.0));
        });
    }

    #[test]
    fn a_long_list_keeps_the_buttons_in_the_window() {
        egui::__run_test_ui(|ui| {
            let mut bottom = |rows: usize| {
                let mut launcher = Launcher::new(ui.ctx(), None, false, false);
                launcher.workspaces = (0..rows).map(|i| format!("project-{i}").into()).collect();
                let window = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(680.0, 400.0));
                let builder = egui::UiBuilder::new().id_salt(rows).max_rect(window);
                let used = ui.scope_builder(builder, |ui| launcher.list(ui)).response;
                used.rect.bottom() - window.bottom()
            };
            assert!(bottom(40) <= 0.0);
            // A short list takes only the space it needs.
            assert!(bottom(1) < bottom(40) - 52.0);
        });
    }

    #[test]
    fn wheel_and_tab_scroll_the_list() {
        let ctx = egui::Context::default();
        let mut launcher = Launcher::new(&ctx, None, false, false);
        launcher.workspaces = (0..40).map(|i| format!("project-{i}").into()).collect();
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(680.0, 400.0));
        // The position of the focused button after a few frames, so that scrolling can settle.
        let mut after = |event: egui::Event| {
            for i in 0..12 {
                let input = egui::RawInput {
                    screen_rect: Some(window),
                    time: Some(ctx.input(|input| input.time) + 0.1),
                    events: if i == 0 {
                        vec![event.clone()]
                    } else {
                        Vec::new()
                    },
                    ..Default::default()
                };
                let mut output = ctx.run_ui(input, |ui| launcher.list(ui));
                output.textures_delta.clear(); // egui asserts that nobody drops them unseen
            }
            let id = ctx.memory(|memory| memory.focused());
            id.and_then(|id| ctx.read_response(id)).map(|r| r.rect)
        };
        let tab = egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        after(egui::Event::PointerMoved(window.center()));
        let first = after(tab.clone()).unwrap();
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -60.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        };
        assert!(after(wheel).unwrap().top() < first.top() - 30.0);
        for _ in 0..6 {
            let focused = after(tab.clone()).unwrap();
            assert!(window.contains_rect(focused), "{focused:?}");
        }
    }

    /// Where a text containing `needle` was painted, and in how many lines. The topmost one:
    /// a menu lies over the start page.
    fn painted(output: &egui::FullOutput, needle: &str) -> Option<(egui::Rect, usize)> {
        output
            .shapes
            .iter()
            .rev()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.job.text.contains(needle) => Some((
                    text.galley.rect.translate(text.pos.to_vec2()),
                    text.galley.rows.len(),
                )),
                _ => None,
            })
    }

    #[test]
    fn a_long_error_wraps_inside_the_window() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut launcher = Launcher::new(&ctx, None, false, false);
        launcher.error = Some(format!("Not a folder: C:\\{}", "long-name\\".repeat(30)));
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(453.0, 600.0));
        let input = egui::RawInput {
            screen_rect: Some(window),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| launcher.list(ui));
        output.textures_delta.clear();
        let (rect, lines) = painted(&output, "Not a folder").unwrap();
        assert!(
            lines > 1 && window.x_range().contains(rect.right()),
            "{lines} {rect:?}"
        );
    }

    /// A few frames of the window with no workspace open (menu bar and start page), with `events` in the first, so that scrolling settles.
    fn settle(
        ctx: &egui::Context,
        launcher: &mut Launcher,
        window: egui::Rect,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut events = Some(events);
        let mut app_frame = eframe::Frame::_new_kittest();
        let mut frame = || {
            let input = egui::RawInput {
                screen_rect: Some(window),
                time: Some(ctx.input(|input| input.time) + 0.1),
                events: events.take().unwrap_or_default(),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| eframe::App::ui(launcher, ui, &mut app_frame));
            output.textures_delta.clear();
            output
        };
        for _ in 0..11 {
            frame();
        }
        frame()
    }

    fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn start_page(width: f32, height: f32, rows: usize) -> (egui::Context, Launcher, egui::Rect) {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut launcher = Launcher::new(&ctx, None, false, false);
        launcher.workspaces = (0..rows).map(|i| format!("project-{i}").into()).collect();
        launcher.error = None;
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
        (ctx, launcher, window)
    }

    fn focused(ctx: &egui::Context) -> egui::Rect {
        let id = ctx
            .memory(|memory| memory.focused())
            .unwrap_or_else(|| panic!("no focus at {}", ctx.input(|i| i.time)));
        ctx.read_response(id).unwrap().rect
    }

    /// Controls in the menu bar before the page.
    const BAR_STOPS: usize = 3;

    #[test]
    fn tab_reaches_every_control_of_a_low_window() {
        let long_error = format!("Not a folder: C:\\{}", "long-name\\".repeat(40));
        for (width, height, rows, error) in [
            (453.0, 267.0, 40, None),
            (453.0, 267.0, 1, None),
            (680.0, 400.0, 40, Some(long_error)),
        ] {
            let (ctx, mut launcher, window) = start_page(width, height, rows);
            launcher.error = error;
            let _ = settle(&ctx, &mut launcher, window, vec![egui::Event::PointerGone]);
            let mut press = |modifiers| {
                settle(
                    &ctx,
                    &mut launcher,
                    window,
                    vec![key(egui::Key::Tab, modifiers)],
                )
            };
            for name in ["Add folder...", "Open folder..."] {
                let output = press(egui::Modifiers::SHIFT);
                let (text, _) = painted(&output, name).unwrap();
                let button = focused(&ctx);
                assert!(button.contains(text.center()), "{name} {rows}: {button:?}");
                assert!(window.contains_rect(button), "{name} {rows}: {button:?}");
            }
            // From nothing focused: the menu bar, then a control of the first row, which the
            // page has scrolled past.
            ctx.memory_mut(|memory| memory.surrender_focus(memory.focused().unwrap()));
            for _ in 0..=BAR_STOPS {
                press(egui::Modifiers::NONE);
            }
            let in_row = focused(&ctx);
            assert!(in_row.height() == 52.0, "not in a row: {in_row:?}");
            assert!(window.contains_rect(in_row), "row {rows}: {in_row:?}");
        }
    }

    #[test]
    fn tab_into_a_row_below_the_fold_brings_it_into_view() {
        let (ctx, mut launcher, window) = start_page(453.0, 267.0, 40);
        // A long error pushes the card below the window.
        launcher.error = Some(format!("Not a folder: C:\\{}", "long-name\\".repeat(60)));
        let _ = settle(&ctx, &mut launcher, window, vec![egui::Event::PointerGone]);
        for _ in 0..=BAR_STOPS {
            let tab = key(egui::Key::Tab, egui::Modifiers::NONE);
            let _ = settle(&ctx, &mut launcher, window, vec![tab]);
        }
        let in_row = focused(&ctx);
        assert!(in_row.height() == 52.0, "not in a row: {in_row:?}");
        assert!(window.contains_rect(in_row), "{in_row:?}");
    }

    #[test]
    fn the_whole_page_scrolls_only_when_the_window_is_too_low() {
        for (width, height, scrolls) in [
            (453.0, 267.0, true),
            (680.0, 400.0, false),
            (960.0, 680.0, false),
        ] {
            let (ctx, mut launcher, window) = start_page(width, height, 40);
            // Over the title, outside the rows.
            let pointer = egui::Event::PointerMoved(egui::pos2(width / 2.0, 60.0));
            let before = settle(&ctx, &mut launcher, window, vec![pointer]);
            let wheel = egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -1000.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            };
            let after = settle(&ctx, &mut launcher, window, vec![wheel]);
            let title = |output| painted(output, "Workspaces").map(|(rect, _)| rect.top());
            assert_eq!(title(&after) != title(&before), scrolls, "{width}x{height}");
            let (button, _) = painted(&after, "Add folder...").unwrap();
            assert!(window.contains_rect(button), "{width}x{height}: {button:?}");
            // Scrolled to the end, the rows area is fully in view and not squeezed.
            let rows = after.shapes.iter().find(|clipped| {
                matches!(&clipped.shape, egui::Shape::Text(text) if text.galley.job.text.starts_with("project-"))
            });
            assert!(rows.unwrap().clip_rect.height() >= MIN_ROWS_HEIGHT - 0.5);
        }
    }

    fn click(at: egui::Pos2) -> Vec<egui::Event> {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        vec![egui::Event::PointerMoved(at), button(true), button(false)]
    }

    #[test]
    fn open_recent_scrolls_to_the_last_entry() {
        let (ctx, mut launcher, window) = start_page(680.0, 400.0, 40);
        // Longer than the other entries, to show that the menu is as wide as its longest one.
        // open() resolves relative paths before looking them up in the recent list.
        let long = if cfg!(windows) {
            format!("C:\\{}last", "long-name\\".repeat(7))
        } else {
            format!("/{}last", "long-name/".repeat(7))
        };
        launcher.workspaces[39] = long.clone().into();
        let mut send = |events: Vec<egui::Event>| settle(&ctx, &mut launcher, window, events);
        let center = |output: &egui::FullOutput, text| painted(output, text).unwrap().0.center();
        let output = send(vec![egui::Event::PointerGone]);
        let output = send(click(center(&output, "File")));
        let output = send(click(center(&output, "Open recent")));
        let first = center(&output, "project-5");
        send(vec![egui::Event::PointerMoved(first)]);
        let output = send(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -5000.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        }]);
        let (last, lines) = output
            .shapes
            .iter()
            .rev()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.job.text == long => {
                    let rect = text.galley.rect.translate(text.pos.to_vec2());
                    assert!(clipped.clip_rect.contains_rect(rect), "clipped: {rect:?}");
                    // The menu uses the window height, not the 64 pt a scroll area may fall to.
                    assert!(clipped.clip_rect.height() > 300.0, "a squeezed menu");
                    Some((rect, text.galley.rows.len()))
                }
                _ => None,
            })
            .unwrap();
        assert!(window.contains_rect(last) && lines == 1, "{lines} {last:?}");
        send(click(last.center()));
        // The click opened it and closed the menu.
        let output = send(Vec::new());
        assert!(painted(&output, "Open recent").is_none());
        assert_eq!(launcher.open.unwrap().root, PathBuf::from(long));
    }

    #[test]
    fn every_page_opens_from_the_menu_bar_and_closes() {
        // The smallest window, at 100% and at 150%.
        for (width, height) in [(680.0, 400.0), (453.0, 267.0)] {
            let (ctx, mut launcher, window) = start_page(width, height, 1);
            for page in [
                Page::How,
                Page::Statuses,
                Page::Shortcuts,
                Page::Privacy,
                Page::Licenses,
                Page::About,
                Page::Delete,
            ] {
                let mut output = settle(&ctx, &mut launcher, window, Vec::new());
                let mut names = vec![page.title()];
                if page != Page::Delete {
                    names.insert(0, "Documentation");
                }
                for name in names {
                    let at = painted(&output, name).unwrap().0;
                    assert!(window.contains_rect(at), "{name}: {at:?}");
                    output = settle(&ctx, &mut launcher, window, click(at.center()));
                }
                assert_eq!(launcher.page, Some(page));
                let close = painted(&output, "Close").unwrap().0;
                assert!(window.contains_rect(close), "{page:?}: {close:?}");
                settle(&ctx, &mut launcher, window, click(close.center()));
                assert_eq!(launcher.page, None);
            }
        }
    }

    #[test]
    fn the_hover_background_leaves_room_around_a_menu_name() {
        let (ctx, mut launcher, window) = start_page(960.0, 680.0, 1);
        let output = settle(&ctx, &mut launcher, window, Vec::new());
        for name in ["File", "Documentation", "Want to delete sessions?"] {
            let text = painted(&output, name).unwrap().0;
            let over = vec![egui::Event::PointerMoved(text.center())];
            let output = settle(&ctx, &mut launcher, window, over);
            let room = output.shapes.iter().any(|clipped| match &clipped.shape {
                egui::Shape::Rect(shape) => {
                    let (left, right) = (
                        text.left() - shape.rect.left(),
                        shape.rect.right() - text.right(),
                    );
                    shape.fill.a() > 0
                        && (7.0..10.0).contains(&left)
                        && (7.0..10.0).contains(&right)
                        && clipped.clip_rect.contains_rect(shape.rect)
                }
                _ => false,
            });
            assert!(room, "{name}");
        }
    }

    #[test]
    fn a_page_opened_from_the_keyboard_closes_the_menu() {
        let (ctx, mut launcher, window) = start_page(960.0, 680.0, 1);
        let mut output = settle(&ctx, &mut launcher, window, Vec::new());
        for pressed in [
            egui::Key::Tab,
            egui::Key::Tab,
            egui::Key::Enter,
            egui::Key::Tab,
            egui::Key::Enter,
        ] {
            let event = key(pressed, egui::Modifiers::NONE);
            output = settle(&ctx, &mut launcher, window, vec![event]);
        }
        assert_eq!(launcher.page, Some(Page::How));
        assert!(painted(&output, "Report a problem").is_none());
    }

    #[test]
    fn a_listed_folder_opens_without_being_checked() {
        let (_, mut launcher, _) = start_page(960.0, 680.0, 0);
        let gone = |name| env::temp_dir().join(format!("max-{name}-{}", std::process::id()));
        let (listed, unlisted) = (gone("listed-gone"), gone("unlisted-gone"));
        launcher.workspaces = vec![listed.clone(), gone("other")];
        let list = launcher.workspaces.clone();

        launcher.open(unlisted);
        assert!(launcher.error.as_ref().unwrap().starts_with("Not a folder"));
        assert!(launcher.open.is_none());

        // A save would reload `workspaces` from the file or leave an error, so neither was touched.
        launcher.open(listed.clone());
        assert_eq!(launcher.open.unwrap().root, listed);
        assert_eq!(launcher.error, None);
        assert_eq!(launcher.workspaces, list);
    }

    #[test]
    fn tab_reaches_the_last_entry_of_open_recent() {
        let (ctx, mut launcher, window) = start_page(680.0, 400.0, 40);
        let mut send = |events: Vec<egui::Event>| settle(&ctx, &mut launcher, window, events);
        let center = |output: &egui::FullOutput, text| painted(output, text).unwrap().0.center();
        let output = send(vec![egui::Event::PointerGone]);
        let output = send(click(center(&output, "File")));
        send(click(center(&output, "Open recent")));
        let tab = || vec![key(egui::Key::Tab, egui::Modifiers::NONE)];
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        // Each Tab goes one widget on; the last entry must show up under the focus.
        let reached = (0..60).any(|_| {
            let output = send(tab());
            let id = ctx.memory(|memory| memory.focused());
            let focus = id.and_then(|id| ctx.read_response(id)).map(|r| r.rect);
            let entry = painted(&output, "project-39").map(|(rect, _)| rect.center());
            focus
                .zip(entry)
                .is_some_and(|(focus, entry)| window.contains_rect(focus) && focus.contains(entry))
        });
        assert!(reached);
    }

    #[test]
    fn the_start_is_confirmed_once_after_the_first_painted_frame() {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        static CONFIRMED: AtomicUsize = AtomicUsize::new(0);
        let ctx = egui::Context::default();
        let mut launcher = Launcher::new(&ctx, None, false, false);
        launcher.after_first_frame = Some(|| {
            CONFIRMED.fetch_add(1, Relaxed);
        });
        let mut app_frame = eframe::Frame::_new_kittest();
        // The first frame as eframe runs it, with a second pass before anything is painted.
        let mut passes = 0;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            eframe::App::logic(&mut launcher, ui.ctx(), &mut app_frame);
            eframe::App::ui(&mut launcher, ui, &mut app_frame);
            passes += 1;
            ui.ctx().request_discard("a second pass");
        });
        output.textures_delta.clear();
        assert_eq!((passes, CONFIRMED.load(Relaxed)), (2, 0));
        // `logic` alone, as for a window that was minimized right away.
        for _ in 0..2 {
            let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| {
                eframe::App::logic(&mut launcher, ctx, &mut app_frame)
            });
            assert_eq!(CONFIRMED.load(Relaxed), 1);
        }
    }

    #[test]
    fn logic_alone_sends_the_title_with_the_attention_count() {
        use crate::model::{ProcState, TurnState};
        use crate::ui::tests::{app, crowded};
        let ctx = egui::Context::default();
        let mut launcher = Launcher::new(&ctx, None, false, false);
        let mut app_frame = eframe::Frame::_new_kittest();
        // As for a minimized window; returns the title that was sent, if any.
        let mut sent = |launcher: &mut Launcher| {
            let output = ctx.run_logic(&egui::RawInput::default(), |ctx| {
                eframe::App::logic(launcher, ctx, &mut app_frame)
            });
            let mut commands = output.viewport_commands.into_values().flatten();
            commands.find_map(|command| match command {
                egui::ViewportCommand::Title(title) => Some(title),
                _ => None,
            })
        };
        assert_eq!(sent(&mut launcher).unwrap(), "Multi-Agent Explorer");

        let (refreshes, receiver) = mpsc::channel();
        launcher.open = Some(App {
            refreshes: receiver,
            ..app()
        });
        let plain = "example - Multi-Agent Explorer";
        assert_eq!(sent(&mut launcher).unwrap(), plain, "before the first scan");

        let interrupted = |count| {
            Some(crate::ui::Refresh {
                sessions: crowded(&[(count, ProcState::Dead, TurnState::InProgress)]).sessions,
                plan: None,
                finished: std::time::Instant::now(),
                errors: Vec::new(),
            })
        };
        for count in [1, 2] {
            refreshes.send(interrupted(count)).unwrap();
            let title = format!("({count}) {plain}");
            assert_eq!(sent(&mut launcher), Some(title));
        }
        assert_eq!(sent(&mut launcher), None, "unchanged");
        refreshes.send(None).unwrap();
        assert_eq!(sent(&mut launcher).unwrap(), plain, "scan error");
        refreshes.send(interrupted(1)).unwrap();
        assert!(sent(&mut launcher).is_some());
        refreshes.send(interrupted(0)).unwrap();
        assert_eq!(sent(&mut launcher).unwrap(), plain, "nobody waits");
    }

    #[test]
    fn refresh_keeps_the_view_and_another_workspace_starts_clean() {
        use crate::model::{ProcState, TurnState};
        use crate::ui::{Tab, tests::crowded};

        let (_, mut launcher, _) = start_page(960.0, 680.0, 0);
        // Listed, so that nothing is saved; missing, so that no scan reads real session files.
        let gone = |name| env::temp_dir().join(format!("max-{name}-{}", std::process::id()));
        launcher.workspaces = vec![gone("view"), gone("other-view")];
        launcher.open(gone("view"));
        let sessions = crowded(&[(1, ProcState::Dead, TurnState::Done)]).sessions;
        let selected = Some((sessions[0].provider, sessions[0].id.clone()));
        let app = launcher.open.as_mut().unwrap();
        app.sessions = sessions.clone();
        app.selected = selected.clone();
        app.tab = Tab::Overview;
        app.filters.set_view(&sessions);

        launcher.refresh();
        let app = launcher.open.as_ref().unwrap();
        assert!(app.sessions.is_empty() && !app.scanned);
        assert!(app.selected == selected && app.tab == Tab::Overview);
        // Search, role filter, attention filter, open group, cached rows.
        let kept = ("find me", Some("Backend"), true, true, false);
        assert_eq!(app.filters.view(&sessions[0]), kept);

        launcher.open(gone("other-view"));
        let app = launcher.open.as_ref().unwrap();
        assert!(app.selected.is_none() && app.tab == Tab::Sessions);
        let clean = ("", None, false, false, false);
        assert_eq!(app.filters.view(&sessions[0]), clean);
    }

    #[test]
    fn a_held_f5_restarts_the_scanner_once() {
        let (ctx, mut launcher, window) = start_page(960.0, 680.0, 0);
        // A missing folder, so that no scan reads real session files.
        let missing = env::temp_dir().join(format!("max-held-f5-{}", std::process::id()));
        launcher.open = Some(App::new(&ctx, missing));
        let mut app_frame = eframe::Frame::_new_kittest();
        let mut restarts = 0;
        for _ in 0..20 {
            // A mark that only a new `App` loses.
            launcher.open.as_mut().unwrap().partial = vec!["mark"];
            let input = egui::RawInput {
                screen_rect: Some(window),
                // Pressed and never released: egui marks all but the first as a repeat.
                events: vec![key(egui::Key::F5, egui::Modifiers::NONE)],
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                eframe::App::ui(&mut launcher, ui, &mut app_frame)
            });
            output.textures_delta.clear();
            restarts += usize::from(launcher.open.as_ref().unwrap().partial.is_empty());
        }
        assert_eq!(restarts, 1);
    }

    #[test]
    fn folders_are_checked_in_the_background() {
        let (ctx, mut launcher, window) = start_page(960.0, 680.0, 0);
        let there = env::temp_dir();
        let gone = there.join(format!("max-no-such-folder-{}", std::process::id()));
        launcher.workspaces = vec![there.clone(), gone.clone()];
        // No result yet: nothing is called missing, not even the folder that is.
        let output = settle(&ctx, &mut launcher, window, vec![egui::Event::PointerGone]);
        assert!(painted(&output, "(missing)").is_none());

        launcher.check_folders();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !(launcher.exists.contains_key(&there) && launcher.exists.contains_key(&gone)) {
            assert!(std::time::Instant::now() < deadline, "no answer");
            std::thread::yield_now();
            launcher.receive_checks();
        }
        assert!(launcher.exists[&there].0);
        assert!(!launcher.exists[&gone].0);
        let output = settle(&ctx, &mut launcher, window, Vec::new());
        assert!(painted(&output, "(missing)").is_some());

        // A late answer about a folder that left the list is dropped.
        launcher.workspaces = vec![there];
        launcher.exists.remove(&gone);
        launcher
            .check_sender
            .send((gone.clone(), false, 1))
            .unwrap();
        launcher.receive_checks();
        assert!(!launcher.exists.contains_key(&gone));
    }

    #[test]
    fn a_late_older_folder_check_does_not_replace_a_newer_one() {
        let (_, mut launcher, _) = start_page(960.0, 680.0, 1);
        let folder = launcher.workspaces[0].clone();
        for check in [(true, 2), (false, 1)] {
            let result = (folder.clone(), check.0, check.1);
            launcher.check_sender.send(result).unwrap();
            launcher.receive_checks();
        }
        assert_eq!(launcher.exists[&folder], (true, 2));

        // A folder that was just opened also beats a check that was already running.
        // Not through `open`: that saves to the real workspace list.
        launcher.exists.clear();
        launcher.check_folders();
        let running = launcher.check_count;
        launcher.found(folder.clone());
        let result = (folder.clone(), false, running);
        launcher.check_sender.send(result).unwrap();
        launcher.receive_checks();
        assert!(launcher.exists[&folder].0);
    }

    #[test]
    fn workspace_list_round_trips_and_drops_blanks_and_duplicates() {
        let list = parse("C:\\a\n\n  C:\\b  \nC:\\a\n");
        assert_eq!(list, [PathBuf::from("C:\\a"), PathBuf::from("C:\\b")]);
        assert_eq!(parse(&format(&list)), list);
    }
}
