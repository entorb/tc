//! Torben's Commander desktop app: `tc_gui::app` drawn with egui.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod crash;
#[cfg(any(windows, target_os = "macos"))]
mod dragout;
mod draw;
mod icon;
mod keys;
mod primary;

use std::fs::File;
use std::io::Write;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use anyhow::Context;
use eframe::egui::{self, ViewportCommand};
use tc_core::panel::Panel;
use tc_edit::view::Viewer;
use tc_gui::app::{App, Mode, report};

/// Shortest time between two frames on Windows, where vsync is off: some OpenGL drivers
/// busy-wait for it (a full core while the mouse moves).
const FRAME: Duration = Duration::from_millis(16);

/// Shortest time before a frame that only follows the mouse: egui redraws the whole window on
/// every pointer move and eframe offers no way to skip it.
const MOUSE_FRAME: Duration = Duration::from_millis(33);

/// Wheel distance (points) of one 3-line scroll step in viewer and editor.
const WHEEL_STEP: f32 = 40.0;

struct Gui {
    app: App,
    look: draw::Look,
    wheel: f32,
    /// Start of the last frame.
    drawn: Instant,
    /// Running `:` command: process, its command text and the file collecting its output.
    running: Option<(Child, String, tempfile::NamedTempFile)>,
    /// Output file of the last command, kept while the viewer may show it.
    output: Option<tempfile::NamedTempFile>,
}

/// Text on the system clipboard (egui does not hand it over when clipboard shortcuts are off).
fn system_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

fn main() -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    fix_macos_path();
    let _crash = crash::init();
    run().inspect_err(|e| report(&format!("{e:#}")))
}

/// macOS `launchd` starts `.app` bundles with `PATH=/usr/bin:/bin:/usr/sbin:/sbin`; append
/// Homebrew and Docker Desktop CLI dirs so `docker` / `podman` / `kubectl` resolve by name.
#[cfg(target_os = "macos")]
fn fix_macos_path() {
    let mut extra = vec![
        std::path::PathBuf::from("/opt/homebrew/bin"),
        std::path::PathBuf::from("/usr/local/bin"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        extra.push(std::path::PathBuf::from(home).join(".docker/bin"));
    }
    let current = std::env::var_os("PATH");
    let path = path_with_dirs(current.as_deref(), &extra);
    // SAFETY: runs first in main, before crash::init or workers spawn threads (std safety doc).
    unsafe { std::env::set_var("PATH", path) }
}

/// `path` with existing `extra` dirs not already listed appended (existing `PATH` order kept).
/// `None` (`PATH` unset) starts from the system default; an explicit `PATH` (even empty) is kept.
#[cfg(any(target_os = "macos", test))]
fn path_with_dirs(
    path: Option<&std::ffi::OsStr>,
    extra: &[std::path::PathBuf],
) -> std::ffi::OsString {
    const DEFAULT: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
    let current = path.unwrap_or_else(|| std::ffi::OsStr::new(DEFAULT));
    // DEFAULT is macOS colon-separated: tests also call this on Windows (where PATH splits on `;`)
    let mut dirs: Vec<std::path::PathBuf> = match path {
        Some(_) => std::env::split_paths(current).collect(),
        None => DEFAULT.split(':').map(std::path::PathBuf::from).collect(),
    };
    for dir in extra {
        if dir.is_dir() && !dirs.contains(dir) {
            dirs.push(dir.clone());
        }
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| current.to_os_string())
}

fn run() -> anyhow::Result<()> {
    let cwd = std::env::current_dir().context("cannot read current directory")?;
    let open = || Panel::open(&cwd).with_context(|| format!("cannot open {}", cwd.display()));
    let mut app = App::new(open()?, open()?);
    app.load_config()?;
    app.start_update_check();
    let title = match tc_gui::app::VERSION {
        Some(version) => format!("Torben's Commander {version}"),
        None => "Torben's Commander".to_owned(),
    };
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([1280.0, 800.0])
            .with_icon(floppy_icon()),
        // Ctrl+C/X/V reach the app as keys: egui swallows Ctrl+V when the clipboard holds no text (files)
        clipboard_shortcuts: false,
        ..Default::default()
    };
    options.glow_options.vsync = !cfg!(windows);
    let gui = Gui {
        app,
        look: draw::Look::default(),
        wheel: 0.0,
        drawn: Instant::now(),
        running: None,
        output: None,
    };
    eframe::run_native(
        "tc",
        options,
        Box::new(|cc| {
            draw::setup_fonts(&cc.egui_ctx);
            // Ctrl+= / Ctrl+- go to the app, which saves the zoom
            cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
            Ok(Box::new(gui))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}

/// Time that must separate the frame with `events` from the one before; `held`: a mouse button
/// is down (drags stay smooth).
fn frame_gap(events: &[egui::Event], held: bool) -> Duration {
    let hover = !held
        && !events.is_empty()
        && events
            .iter()
            .all(|e| matches!(e, egui::Event::PointerMoved(_) | egui::Event::MouseMoved(_)));
    if hover {
        MOUSE_FRAME
    } else if cfg!(windows) {
        FRAME
    } else {
        Duration::ZERO
    }
}

impl eframe::App for Gui {
    /// Runs before each frame: the place to hold it back.
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let held = ctx.input(|i| i.pointer.any_down());
        let gap = frame_gap(&input.events, held);
        std::thread::sleep(gap.saturating_sub(self.drawn.elapsed()));
        self.drawn = Instant::now();
    }

    #[cfg_attr(not(any(windows, target_os = "macos")), expect(unused_variables))]
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.input(&ctx);
        self.app.tick();
        if let Some(text) = self.app.copied.take() {
            ctx.copy_text(text);
        }
        if let Some((cmd, dir, url)) = self.app.run.take() {
            self.start(cmd, &dir, url);
        }
        self.poll_command();
        if ctx.zoom_factor() != self.app.zoom {
            ctx.set_zoom_factor(self.app.zoom);
        }
        draw::draw(ui, &mut self.app, &mut self.look);
        #[cfg(any(windows, target_os = "macos"))]
        dragout::poll(&ctx, frame, &mut self.app);
        if self.app.quit {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        // worker results (copy progress, find, Dir Size, dir loads) show up without input
        let command = if self.running.is_some() {
            Duration::from_millis(100)
        } else {
            Duration::MAX
        };
        ctx.request_repaint_after(self.app.tick_interval().min(command));
    }

    /// Also runs when the window is closed, not only on F10.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Err(e) = self.app.save_session() {
            eprintln!("tc: {e:#}");
        }
    }
}

impl Gui {
    fn input(&mut self, ctx: &egui::Context) {
        let (events, alt, wheel) = ctx.input(|i| {
            let alt = i.modifiers.alt && !i.modifiers.ctrl;
            (i.events.clone(), alt, i.smooth_scroll_delta.y)
        });
        // macOS layouts type `[`, `@`, `|` with Option: keep that text, drop the Alt+key
        let field = draw::field_active(ctx);
        let typed = cfg!(target_os = "macos") && alt && keys::option_typed(&events);
        // Esc on an open right-click menu only closes the menu (egui does that), not the viewer / editor
        let menu = egui::Popup::is_any_open(ctx);
        for ev in &events {
            if (typed && keys::is_alt_char(ev))
                || (menu
                    && matches!(
                        ev,
                        egui::Event::Key {
                            key: egui::Key::Escape,
                            ..
                        }
                    ))
            {
                continue;
            }
            // an inline editor with the keyboard takes typing, Enter, Ctrl+Z and paste itself
            let editing = self.app.rename_editor_focused();
            // in the file panel Ctrl+V pastes files; elsewhere clipboard keys act on text
            if (field || editing || !self.app.panel_keys())
                && let Some(clip) = keys::field_clipboard(ev, || system_text().unwrap_or_default())
            {
                match clip {
                    // a focused text field (`:` line, prompts, rename editor) copies, cuts, pastes itself
                    _ if field || editing => ctx.input_mut(|i| i.events.push(clip)),
                    egui::Event::Paste(t) => {
                        if !t.is_empty() {
                            self.app.on_paste(t);
                        }
                    }
                    // Ctrl+C / Ctrl+X stay app keys (editor, process monitor)
                    _ => {
                        if let Some(keys::Input::Key(k)) = keys::translate(ev, false) {
                            self.app.on_key(k);
                        }
                    }
                }
                continue;
            }
            match keys::translate_for(ev, alt && !typed, field) {
                Some(keys::Input::Key(k)) if editing && !keys::app_key_in_editor(&k) => {}
                Some(keys::Input::Paste(_)) if editing => {}
                Some(keys::Input::Key(k)) => self.app.on_key(k),
                Some(keys::Input::Paste(t)) => self.app.on_paste(t),
                None => {}
            }
        }
        self.scroll(wheel);
    }

    /// Wheel steps in the viewer, editor and other screens the app scrolls itself; the panels
    /// scroll natively.
    fn scroll(&mut self, wheel: f32) {
        if !matches!(
            self.app.mode,
            Mode::View { .. }
                | Mode::Edit { .. }
                | Mode::Top(_)
                | Mode::Ncdu(_)
                | Mode::MultiRename(_)
        ) || self.app.rename_editor_focused()
        {
            self.wheel = 0.0;
            return;
        }
        self.wheel += wheel;
        while self.wheel.abs() >= WHEEL_STEP {
            let up = self.wheel > 0.0;
            self.wheel -= WHEEL_STEP.copysign(self.wheel);
            self.app.on_wheel(if up { -3 } else { 3 });
        }
    }

    /// Run a `:` command without a terminal: output goes to a temp file shown in the viewer when done.
    // shortcut: no interactive commands (vim, ssh password prompt), upgrade by spawning a system terminal if wanted
    fn start(&mut self, cmd: String, dir: &std::path::Path, url: Option<String>) {
        let command = match url {
            Some(url) => tc_remote::ssh_command(&url, &cmd, &tc_core::vfs::rpath(dir)),
            None => Ok(tc_core::cmdline::shell_command(&cmd, dir)),
        };
        let spawned = command.map_err(|e| e.to_string()).and_then(|mut c| {
            let out = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
            let err = out.reopen().map_err(|e| e.to_string())?;
            let stdout = out.reopen().map_err(|e| e.to_string())?;
            let child = c
                .stdin(Stdio::null())
                .stdout(stdout)
                .stderr(err)
                .spawn()
                .map_err(|e| e.to_string())?;
            Ok((child, out))
        });
        match spawned {
            Ok((child, out)) => {
                self.app.note = format!("running: {cmd}");
                self.running = Some((child, cmd, out));
            }
            Err(e) => {
                // the command line may hold passwords: report the error only
                report(&format!("command: {e}"));
                self.app.mode = Mode::Message(format!("{cmd}: {e}"));
            }
        }
    }

    fn poll_command(&mut self) {
        let Some((child, cmd, out)) = &mut self.running else {
            return;
        };
        // never replace an open editor, dialog or Dir Size: the output waits until the panels show
        if !matches!(self.app.mode, Mode::Normal) {
            return;
        }
        let status = match child.try_wait() {
            Ok(None) => return,
            Ok(Some(s)) if s.success() => "done".to_owned(),
            Ok(Some(s)) => s.to_string(),
            Err(e) => e.to_string(),
        };
        let title = format!("{cmd} [{status}]");
        let appended = File::options()
            .append(true)
            .open(out.path())
            .and_then(|mut f| writeln!(f, "\n[tc] {status}"));
        let view = appended.and_then(|()| Viewer::open(out.path()));
        if let Some((_, _, out)) = self.running.take() {
            self.output = Some(out);
        }
        self.app.reload_all();
        self.app.note.clear();
        self.app.mode = match view {
            Ok(view) => Mode::View { title, view },
            Err(e) => {
                report(&format!("command output: {e}"));
                Mode::Message(format!("{title}: {e}"))
            }
        };
    }
}

/// Window / taskbar icon.
fn floppy_icon() -> egui::IconData {
    egui::IconData {
        rgba: icon::floppy_rgba(),
        width: icon::N,
        height: icon::N,
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, MOUSE_FRAME, egui, frame_gap, path_with_dirs};

    /// Only plain mouse movement is slowed down: keys, clicks, drags and worker frames are not.
    #[test]
    fn only_hover_frames_are_held_back() {
        let moved = egui::Event::PointerMoved(egui::pos2(1.0, 2.0));
        let hover = [moved.clone(), egui::Event::MouseMoved(egui::vec2(1.0, 0.0))];
        assert_eq!(frame_gap(&hover, false), MOUSE_FRAME);
        let short = Duration::from_millis(16);
        assert!(frame_gap(&hover, true) <= short);
        assert!(frame_gap(&[], false) <= short);
        assert!(frame_gap(&[moved, egui::Event::Text("a".into())], false) <= short);
    }

    #[test]
    fn path_with_dirs_appends_only_existing_missing_dirs() {
        use std::path::PathBuf;

        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        let brew = tmp.path().join("opt/homebrew/bin");
        let docker = tmp.path().join(".docker/bin");
        for d in [&bin, &brew, &docker] {
            std::fs::create_dir_all(d).unwrap();
        }
        let current = std::env::join_paths([&bin, &brew]).unwrap();
        let extra = vec![
            brew.clone(),
            brew.join(""),
            docker.clone(),
            tmp.path().join("missing"),
        ];
        let merged = path_with_dirs(Some(&current), &extra);
        let got: Vec<PathBuf> = std::env::split_paths(&merged).collect();
        assert_eq!(got, vec![bin, brew, docker]);
    }

    #[test]
    fn path_with_dirs_unset_uses_system_dirs_explicit_path_kept() {
        use std::path::PathBuf;

        let tmp = tempfile::tempdir().unwrap();
        let extra = vec![tmp.path().join("homebrew-bin")];
        std::fs::create_dir(&extra[0]).unwrap();

        let merged = path_with_dirs(None, &extra);
        let got: Vec<PathBuf> = std::env::split_paths(&merged).collect();
        assert_eq!(
            got,
            [
                PathBuf::from("/usr/bin"),
                PathBuf::from("/bin"),
                PathBuf::from("/usr/sbin"),
                PathBuf::from("/sbin"),
                extra[0].clone(),
            ]
        );

        // explicitly supplied PATH is not replaced by the default (even an empty one)
        let custom = path_with_dirs(Some(std::ffi::OsStr::new("/custom/bin")), &extra);
        let got: Vec<PathBuf> = std::env::split_paths(&custom).collect();
        assert_eq!(got, [PathBuf::from("/custom/bin"), extra[0].clone()]);
    }
}
