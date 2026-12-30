use eframe::egui::ViewportBuilder;

pub fn open_url(url: &str) {
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

pub fn viewport(builder: ViewportBuilder) -> ViewportBuilder {
    builder
}

pub fn setup_window(_: &eframe::CreationContext<'_>, _: bool) -> bool {
    false
}
