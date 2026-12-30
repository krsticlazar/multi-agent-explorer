use std::{
    io,
    process::{Command, Stdio},
    thread::{self, JoinHandle},
};

use eframe::egui::ViewportBuilder;

pub fn open_url(url: &str) {
    let mut command = Command::new("xdg-open");
    command.arg(url);
    if let Err(error) = open_in_background(command) {
        eprintln!("Could not start the link opener: {error}");
    }
}

fn open_in_background(mut command: Command) -> io::Result<JoinHandle<()>> {
    // An updated MAX can have a stdout pipe whose reader has exited.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Some desktop handlers keep xdg-open running until the app they opened exits.
    // Start and reap the child in the same thread so the UI never has to wait for it.
    thread::Builder::new().spawn(move || match command.status() {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!("Could not open the link: xdg-open returned {status}"),
        Err(error) => eprintln!("Could not run xdg-open: {error}"),
    })
}

pub fn viewport(builder: ViewportBuilder) -> ViewportBuilder {
    // Winit uses Adwaita client-side decorations where the compositor does not draw them.
    builder
        .with_decorations(true)
        .with_app_id("io.github.krsticlazar.MultiAgentExplorer")
}

pub fn setup_window(_: &eframe::CreationContext<'_>, _: bool) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use std::{env, fs, path::Path, process, time::UNIX_EPOCH};

    use super::*;

    #[test]
    fn viewport_uses_desktop_id_and_decorations() {
        let viewport = viewport(ViewportBuilder::default());
        assert_eq!(
            viewport.app_id.as_deref(),
            Some("io.github.krsticlazar.MultiAgentExplorer")
        );
        assert_eq!(viewport.decorations, Some(true));
    }

    #[test]
    fn background_link_opener_reaps_its_child() {
        let pid_file = env::temp_dir().join(format!(
            "max-opener-{}-{}",
            process::id(),
            UNIX_EPOCH.elapsed().unwrap().as_nanos()
        ));
        let mut command = Command::new("sh");
        command
            .args([
                "-c",
                "test /proc/$$/fd/0 -ef /dev/null &&
                 test /proc/$$/fd/1 -ef /dev/null &&
                 test /proc/$$/fd/2 -ef /dev/null &&
                 printf '%s' \"$$\" > \"$1\"",
                "xdg-open",
            ])
            .arg(&pid_file);
        open_in_background(command).unwrap().join().unwrap();
        let pid = fs::read_to_string(&pid_file).unwrap();
        fs::remove_file(pid_file).unwrap();
        assert!(!Path::new("/proc").join(pid).exists());
    }
}
