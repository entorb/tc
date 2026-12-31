//! Hand files to the desktop, a terminal or an editor; create new files.

use super::{App, Done, Mode, READ_ONLY, REMOTE, VIEW_CAP};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};
use tc_core::archive::{self, Format, TempDir};
use tc_core::cmdline::{self, LineEdit};
use tc_core::vfs::{self, Remote, Side};
use tc_core::{Error, ops};

impl App {
    /// Regular file under the cursor that Enter hands to the desktop (archives open in the panel;
    /// office `.docx` etc. still open in the office app on Enter, Right browses them).
    pub(super) fn default_open(&self) -> Option<PathBuf> {
        self.current_file()
            .filter(|p| Format::detect(p).is_none() || archive::is_office_zip(p))
    }

    /// Enter on a file: tc's viewer for logs, CSV / TSV and SQLite, else the default application.
    pub(super) fn enter_file(&mut self) {
        let Some(path) = self.default_open() else {
            return;
        };
        if cmdline::views_internally(&path) {
            self.open_viewer(path);
        } else {
            self.open_default(path);
        }
    }

    /// Start the default application detached; `xdg-open` and friends return at once.
    pub(super) fn open_default(&mut self, path: PathBuf) {
        let cwd = path.parent().filter(|d| !d.as_os_str().is_empty());
        self.spawn_detached(&path, cmdline::open_command, cwd);
    }

    /// F3 on media and office files: the host's quick preview.
    pub(super) fn open_preview(&mut self, path: PathBuf) {
        let cwd = path.parent().filter(|d| !d.as_os_str().is_empty());
        self.spawn_detached(&path, cmdline::view_command, cwd);
    }

    pub(super) fn spawn_detached(
        &mut self,
        path: &Path,
        command: fn(&Path) -> std::process::Command,
        cwd: Option<&Path>,
    ) {
        use std::process::Stdio;
        let mut c = command(path);
        if let Some(dir) = cwd {
            c.current_dir(dir);
        }
        let spawned = c
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Err(e) = spawned {
            self.mode = Mode::error(format!("{}: {e}", path.display()));
        }
    }

    /// Ctrl+O: system terminal in the active local directory, detached and reaped in the background.
    pub(super) fn start_terminal(&mut self) {
        use std::process::Stdio;
        let panel = &self.panels[self.active];
        if panel.remote().is_some() || panel.archive().is_some() || panel.is_virtual() {
            self.mode = Mode::Message("Terminal: local directories only.".into());
            return;
        }
        let Some(mut cmd) = cmdline::terminal_command(panel.path()) else {
            self.mode = Mode::error("Terminal: no terminal emulator found (set $TERMINAL).".into());
            return;
        };
        match cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
            }
            Err(e) => self.mode = Mode::error(format!("Terminal: {e}")),
        }
    }

    fn ensure_local_writable(&mut self) -> bool {
        let panel = &self.panels[self.active];
        if panel.archive().is_some() {
            self.mode = Mode::Message(READ_ONLY.into());
            return false;
        }
        if panel.remote().is_some() {
            self.mode = Mode::Message(REMOTE.into());
            return false;
        }
        true
    }

    /// Shift+F3: ask for a new file name (empty prompt); local and remote panels.
    pub(super) fn new_file_prompt(&mut self) {
        if self.panels[self.active].archive().is_some() {
            self.mode = Mode::Message(READ_ONLY.into());
            return;
        }
        self.mode = Mode::NewFile(LineEdit::default());
    }

    /// Create `name` unless it exists (never truncates), then edit it in the internal editor.
    /// Remote: touch remotely, edit a local temp copy (like F4) and upload on save.
    pub(super) fn new_file(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let dir = self.panels[self.active].path().to_owned();
        if let Some(r) = self.panels[self.active].remote().cloned() {
            let title = PathBuf::from(format!("{}{}", r.url(), vfs::rpath(&dir.join(name))));
            let name_os = OsString::from(name);
            return self.spawn("Creating", title, 0, false, move |progress, cancel| {
                let res = touch_and_download(&r, &dir, &name_os, progress, cancel);
                Done::Fetched(r, dir.join(&name_os), res)
            });
        }
        let path = dir.join(name);
        if path.is_dir() {
            return;
        }
        if std::fs::symlink_metadata(&path).is_err() {
            if let Err(e) = ops::touch(&dir, &OsString::from(name)) {
                self.mode = Mode::error(e.to_string());
                return;
            }
            self.finish(None);
            self.panels[self.active].focus(OsStr::new(name));
        }
        self.edit_path(path);
    }

    /// Shift+F4: edit the cursor file in the external editor.
    pub(super) fn external_edit_current(&mut self) {
        if self.ensure_local_writable()
            && let Some(path) = self.current_file()
        {
            self.external_edit(path);
        }
    }
}

/// Remote Shift+F3 worker: create `name` empty unless it already exists (never truncates), then
/// download it to a local temp file for the editor. An existing directory aborts silently.
fn touch_and_download(
    r: &Arc<dyn Remote>,
    dir: &Path,
    name: &OsStr,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> tc_core::Result<(TempDir, PathBuf)> {
    // before join/stat: Path::join replaces dir on absolute name, skipping touch_in's check
    let name = ops::single_name(name)?;
    let side = Side::Remote(r.clone());
    let path = dir.join(name);
    match side.stat(&path)? {
        Some(e) if e.is_dir => return Err(Error::Cancelled),
        Some(_) => {}
        None => {
            side.touch_in(dir, name)?;
        }
    }
    vfs::download_temp(r, &path, VIEW_CAP, progress, cancel)
}
