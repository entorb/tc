//! Mouse drag and drop of files: panel to panel, and from outside tc into a panel.

use super::xfer::{copy_jobs, transfer_jobs};
use super::{App, Mode, Op, READ_ONLY};
use crate::KeyCode;
use std::path::PathBuf;
use tc_core::cmdline::LineEdit;
use tc_core::vfs::Side;

impl App {
    /// Drag starts on entry `idx` of panel `i`: the selection if that entry is selected, else the entry.
    pub fn drag_start(&mut self, i: usize, idx: usize) {
        if self.input.is_some() || !matches!(self.mode, Mode::Normal) {
            return;
        }
        let panel = &self.panels[i];
        let Some(e) = panel.entries().get(idx).filter(|e| !e.is_parent()) else {
            return;
        };
        let paths = if panel.is_selected(e) {
            panel.targets()
        } else {
            vec![panel.path().join(&e.name)]
        };
        self.active = i;
        self.drag = Some((i, paths));
    }

    /// Drag released over panel `dst` (None: outside the panels): onto the other panel opens the
    /// copy dialog, `shift` the move dialog.
    pub fn drag_drop(&mut self, dst: Option<usize>, shift: bool) {
        let Some((src, paths)) = self.drag.take() else {
            return;
        };
        if dst != Some(1 - src) || !matches!(self.mode, Mode::Normal) {
            return;
        }
        self.active = src;
        self.confirm_with(if shift { Op::Move } else { Op::Copy }, paths);
    }

    /// The panel drag leaves the window: its files for a native drag (local panels only).
    pub fn drag_out(&mut self) -> Option<Vec<PathBuf>> {
        let (src, _) = self.drag.as_ref()?;
        let panel = &self.panels[*src];
        // remote / archive: the drag stays, a drop on the other panel still copies
        if panel.remote().is_some() || panel.archive().is_some() {
            return None;
        }
        self.drag.take().map(|(_, paths)| paths)
    }

    /// Files dropped from outside tc onto panel `i`: the copy dialog into its directory.
    pub fn drop_files(&mut self, i: usize, paths: Vec<PathBuf>) {
        if paths.is_empty() || self.input.is_some() || !matches!(self.mode, Mode::Normal) {
            return;
        }
        if self.panels[i].archive().is_some() {
            self.mode = Mode::Message(READ_ONLY.into());
            return;
        }
        let dir = self.panels[i].path().display().to_string();
        let text = format!(
            "{}{}",
            dir.trim_end_matches(std::path::is_separator),
            std::path::MAIN_SEPARATOR
        );
        self.drop_dest = Some(i);
        self.mode = Mode::Transfer(Op::Copy, paths, LineEdit::from(text));
    }

    /// Enter / Esc in the copy dialog of dropped files.
    pub(super) fn drop_key(&mut self, code: KeyCode, targets: &[PathBuf], text: &str) {
        let Some(i) = self.drop_dest.take() else {
            return;
        };
        if code != KeyCode::Enter {
            return;
        }
        let to = &self.panels[i];
        let trimmed = super::widgets::trim_file_name(text);
        let text = trimmed.as_str();
        let jobs = transfer_jobs(targets, &to.path().join(text), text);
        let sides = (Side::Local, to.side());
        self.spawn_xfer(Op::Copy.verb(), sides.clone(), move |c, ask| {
            copy_jobs(Op::Copy, &jobs, &sides, c, ask)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::settle;
    use super::super::{App, Mode, Op};
    use crate::{KeyCode, KeyEvent, KeyModifiers};
    use std::fs;
    use tc_core::panel::Panel;

    fn entry(app: &App, side: usize, name: &str) -> usize {
        let names = app.panels[side].entries().iter().map(|e| e.name.clone());
        names.into_iter().position(|n| n == name).unwrap()
    }

    #[test]
    fn drag_to_other_panel_opens_copy_or_move_dialog() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(a.path().join("f"), "x").unwrap();
        let mut app = App::new(
            Panel::open(a.path()).unwrap(),
            Panel::open(b.path()).unwrap(),
        );
        settle(&mut app);
        app.active = 1;
        let idx = entry(&app, 0, "f");
        app.drag_start(0, idx);
        app.drag_drop(Some(0), false); // own panel: nothing
        assert!(matches!(app.mode, Mode::Normal));
        app.drag_start(0, idx);
        app.drag_drop(Some(1), true);
        let Mode::Transfer(Op::Move, targets, text) = &app.mode else {
            panic!("no move dialog");
        };
        assert_eq!(targets, &[a.path().join("f")]);
        assert!(text.text.starts_with(&b.path().display().to_string()));
        assert_eq!(app.active, 0);
    }

    #[test]
    fn dropped_files_copy_into_the_panel() {
        let (a, b, out) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let src = out.path().join("f");
        fs::write(&src, "x").unwrap();
        let mut app = App::new(
            Panel::open(a.path()).unwrap(),
            Panel::open(b.path()).unwrap(),
        );
        app.drop_files(1, vec![src.clone()]);
        assert!(matches!(app.mode, Mode::Transfer(Op::Copy, ..)));
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        settle(&mut app);
        assert_eq!(fs::read(b.path().join("f")).unwrap(), b"x");
        assert!(src.exists(), "a copy, not a move");
        assert!(!a.path().join("f").exists());
    }
}
