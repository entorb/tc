//! Total Commander keys of the panels that map onto existing actions, plus their small helpers.

use super::{App, ENTRY_MENU, Mode, Op};
use crate::{KeyCode, KeyEvent, KeyModifiers};
use std::path::PathBuf;
use tc_core::cmdline::LineEdit;
use tc_core::panel::{EntryFilter, Panel};

impl App {
    /// A Total Commander key of the main panels; false when `key` is none of them.
    pub(super) fn tc_key(&mut self, key: KeyEvent) -> bool {
        let m = key.modifiers;
        let (ctrl, alt, shift) = (
            m.contains(KeyModifiers::CONTROL),
            m.contains(KeyModifiers::ALT),
            m.contains(KeyModifiers::SHIFT),
        );
        let only = |want: KeyModifiers| m == want;
        match key.code {
            KeyCode::F(7) if only(KeyModifiers::ALT) => self.find_open(),
            KeyCode::F(8) if only(KeyModifiers::ALT) => {
                let mut l = LineEdit::default();
                l.prev(&self.history);
                self.mode = Mode::Cmd(l);
            }
            KeyCode::F(5) if only(KeyModifiers::ALT) => self.pack_open(),
            KeyCode::F(6) if only(KeyModifiers::ALT) => self.unpack_open(),
            KeyCode::F(6) if only(KeyModifiers::ALT | KeyModifiers::SHIFT) => self.unpack_here(),
            KeyCode::F(2) if only(KeyModifiers::SHIFT) => self.compare_open(),
            KeyCode::F(5) if only(KeyModifiers::SHIFT) => self.copy_here(),
            KeyCode::F(5) if ctrl && shift => self.link_open(false),
            KeyCode::F(8) if only(KeyModifiers::SHIFT) => self.confirm(Op::Wipe),
            KeyCode::F(10) if only(KeyModifiers::SHIFT) => self.mode = Mode::EntryMenu(0),
            KeyCode::F(10) if only(KeyModifiers::CONTROL) => {
                self.panels[self.active].apply_filter(EntryFilter::default());
            }
            KeyCode::F(12) if only(KeyModifiers::CONTROL) => self.filter_open(),
            KeyCode::Char('s') if only(KeyModifiers::CONTROL) => self.filter_open(),
            KeyCode::Char('b') if only(KeyModifiers::CONTROL) => self.branch_view(),
            KeyCode::Char('d') if only(KeyModifiers::ALT) => self.path_edit_open(self.active),
            KeyCode::Char('C') if ctrl && shift && !alt => self.copy_dir_path(self.active),
            KeyCode::Char('d') if only(KeyModifiers::CONTROL) => {
                self.open_list(Mode::Bookmarks(0));
            }
            KeyCode::Char('l') if only(KeyModifiers::CONTROL) => self.size_marked_dirs(),
            KeyCode::Char('F') if ctrl && shift => self.disconnect_all(),
            KeyCode::Char('W') if ctrl && shift => self.close_other_tabs(),
            KeyCode::Up if only(KeyModifiers::CONTROL) => self.cursor_dir_tab(self.active),
            KeyCode::Up | KeyCode::Down if ctrl && shift => self.cursor_dir_tab(1 - self.active),
            // Shift is often needed to type `+`: ignored
            KeyCode::Char('+') if alt && !ctrl => self.panels[self.active].select_same_ext(),
            KeyCode::Char('-') if alt && !ctrl => self.panels[self.active].deselect_same_ext(),
            _ => return false,
        }
        true
    }

    /// Shift+F10 menu: Up / Down select, Enter runs the entry's key, Esc closes.
    pub(super) fn entry_menu_key(&mut self, code: KeyCode, sel: usize) {
        let last = ENTRY_MENU.len() - 1;
        let sel = match code {
            KeyCode::Esc | KeyCode::F(10) | KeyCode::Char('q') => return,
            KeyCode::Up => sel.saturating_sub(1),
            KeyCode::Down => (sel + 1).min(last),
            KeyCode::Enter => {
                let (_, code, mods) = ENTRY_MENU[sel.min(last)];
                return self.on_key(KeyEvent::new(code, mods));
            }
            _ => sel,
        };
        self.mode = Mode::EntryMenu(sel);
    }

    /// Shift+F5: copy the one cursor or marked entry in its own directory under a new name.
    fn copy_here(&mut self) {
        let panel = &self.panels[self.active];
        if panel.archive().is_some() || panel.is_virtual() {
            self.mode = Mode::Message("Shift+F5 copies inside a real directory only.".into());
            return;
        }
        match panel.targets().as_slice() {
            [] => {}
            [one] => {
                let name = one.file_name().unwrap_or_default().to_string_lossy();
                let text = LineEdit::from(name.into_owned());
                self.mode = Mode::Transfer(Op::Copy, vec![one.clone()], text);
            }
            _ => self.mode = Mode::Message("Shift+F5 copies one entry; F5 copies several.".into()),
        }
    }

    /// Ctrl+L: sizes of the marked directories (else the cursor one), one after the other.
    fn size_marked_dirs(&mut self) {
        let panel = &self.panels[self.active];
        if panel.remote().is_some() || panel.archive().is_some() {
            return;
        }
        let dirs: Vec<PathBuf> = (panel.target_entries().iter())
            .filter(|e| e.is_dir && !e.is_symlink && !e.is_parent())
            .map(|e| panel.path().join(&e.name))
            .collect();
        let side = self.active;
        self.dir_queue = dirs.into_iter().rev().map(|d| (side, d)).collect();
        if let Some((side, d)) = self.dir_queue.pop() {
            self.calc_dir_size(side, d);
        }
    }

    /// Ctrl+Shift+W: close every tab of the active side but the visible one.
    fn close_other_tabs(&mut self) {
        let side = self.active;
        for p in std::mem::take(&mut self.tabs[side]) {
            self.remember_closed(side, &p);
        }
        self.tab[side] = 0;
    }

    /// Ctrl+Up (`to` = this side) / Ctrl+Shift+Up/Down (the other side): the cursor directory
    /// in a new tab there.
    fn cursor_dir_tab(&mut self, to: usize) {
        let panel = &self.panels[self.active];
        let Some(dir) = (panel.current())
            .filter(|e| e.is_dir && !e.is_parent() && panel.archive().is_none())
            .filter(|_| !panel.is_virtual())
            .map(|e| panel.path().join(&e.name))
        else {
            return;
        };
        let tab = match panel.remote().cloned() {
            Some(r) => (panel.duplicate()).and_then(|mut p| p.open_remote(r, dir).map(|()| p)),
            None => Panel::open(&dir),
        };
        match tab {
            Ok(p) => {
                self.active = to;
                self.push_tab(to, p);
            }
            Err(e) => self.mode = Mode::error(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::app::tests::{key, settle, two_panels, with};
    use crate::app::{Mode, Op};
    use crate::{KeyCode, KeyModifiers};

    const C: KeyModifiers = KeyModifiers::CONTROL;
    const S: KeyModifiers = KeyModifiers::SHIFT;
    const A: KeyModifiers = KeyModifiers::ALT;

    fn on(app: &mut crate::app::App, name: &str) {
        let row = app.panels[app.active]
            .entries()
            .iter()
            .position(|e| e.name == name)
            .unwrap();
        app.panels[app.active].set_cursor(row);
    }

    #[test]
    fn aliases_open_their_screens() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = two_panels(tmp.path(), tmp.path());
        let cases = [
            (KeyCode::F(7), A, "FindForm"),
            (KeyCode::F(2), S, "Compare"),
            (KeyCode::Char('s'), C, "Filter"),
            (KeyCode::F(12), C, "Filter"),
            (KeyCode::Char('d'), C, "Bookmarks"),
            (KeyCode::F(10), S, "EntryMenu"),
            (KeyCode::F(8), A, "Cmd"),
        ];
        for (code, mods, want) in cases {
            app.mode = Mode::Normal;
            with(&mut app, code, mods);
            let got = match &app.mode {
                Mode::FindForm(_) => "FindForm",
                Mode::Compare(_) => "Compare",
                Mode::Filter(_) => "Filter",
                Mode::Bookmarks(_) => "Bookmarks",
                Mode::EntryMenu(_) => "EntryMenu",
                Mode::Cmd(_) => "Cmd",
                _ => "other",
            };
            assert_eq!(got, want, "{code:?} {mods:?}");
        }
    }

    #[test]
    fn shift_f8_deletes_permanently_and_shift_f5_copies_here() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.txt"), "a").unwrap();
        let mut app = two_panels(tmp.path(), tmp.path());
        settle(&mut app);
        on(&mut app, "a.txt");
        with(&mut app, KeyCode::F(5), S);
        let Mode::Transfer(Op::Copy, _, l) = &mut app.mode else {
            panic!("no copy prompt");
        };
        l.text = "b.txt".into();
        key(&mut app, KeyCode::Enter);
        crate::app::tests::wait(&mut app);
        assert_eq!(std::fs::read(tmp.path().join("b.txt")).unwrap(), b"a");
        settle(&mut app);
        on(&mut app, "b.txt");
        with(&mut app, KeyCode::F(8), S);
        assert!(matches!(&app.mode, Mode::Confirm(Op::Wipe, _, t) if !t.contains("Trash")));
        key(&mut app, KeyCode::Enter);
        crate::app::tests::wait(&mut app);
        assert!(!tmp.path().join("b.txt").exists());
    }

    #[test]
    fn tabs_from_cursor_dir_and_close_others() {
        let tmp = tempfile::tempdir().unwrap();
        let sub = tmp.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let mut app = two_panels(tmp.path(), tmp.path());
        settle(&mut app);
        on(&mut app, "sub");
        with(&mut app, KeyCode::Up, C);
        assert_eq!(
            (app.panels[0].path(), app.tabs[0].len()),
            (sub.as_path(), 1)
        );
        app.panels[0].parent().unwrap();
        settle(&mut app);
        on(&mut app, "sub");
        with(&mut app, KeyCode::Down, C.union(S));
        assert_eq!((app.active, app.panels[1].path()), (1, sub.as_path()));
        with(&mut app, KeyCode::Char('W'), C.union(S));
        assert!(app.tabs[1].is_empty() && app.panels[1].path() == sub);
        assert_eq!(app.closed_tabs.len(), 1);
    }

    #[test]
    fn ctrl_b_lists_every_file_below_and_ctrl_l_sizes_marked_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        std::fs::create_dir_all(t.join("a/b")).unwrap();
        std::fs::create_dir(t.join("c")).unwrap();
        std::fs::write(t.join("a/x.txt"), "x").unwrap();
        std::fs::write(t.join("a/b/y.txt"), "yy").unwrap();
        std::fs::write(t.join("c/w"), "wwww").unwrap();
        let mut app = two_panels(t, t);
        settle(&mut app);
        with(&mut app, KeyCode::Char('b'), C);
        while matches!(app.mode, Mode::Found(_)) {
            app.tick();
        }
        assert!(app.panels[0].is_virtual());
        let mut names: Vec<_> = (app.panels[0].entries().iter())
            .map(|e| std::path::PathBuf::from(&e.name))
            .collect();
        names.sort();
        assert_eq!(
            names,
            [t.join("a/b/y.txt"), t.join("a/x.txt"), t.join("c/w")]
        );
        // Ctrl+R while the branch search runs searches again and still fills the panel
        key(&mut app, KeyCode::Esc);
        settle(&mut app);
        with(&mut app, KeyCode::Char('b'), C);
        with(&mut app, KeyCode::Char('r'), C);
        assert!(matches!(&app.mode, Mode::Found(f) if f.branch));
        while matches!(app.mode, Mode::Found(_)) {
            app.tick();
        }
        assert_eq!(app.panels[0].entries().len(), 3);
        key(&mut app, KeyCode::Esc);
        settle(&mut app);
        assert!(!app.panels[0].is_virtual());
        with(&mut app, KeyCode::Char('a'), C);
        with(&mut app, KeyCode::Char('l'), C);
        while app.dir_job.is_some() || !app.dir_queue.is_empty() {
            app.tick();
        }
        let size = |n: &str| {
            let p = &app.panels[0];
            p.dir_size(p.entries().iter().find(|e| e.name == n).unwrap())
        };
        assert_eq!((size("a"), size("c")), (Some(3), Some(4)));
    }

    #[test]
    fn alt_plus_minus_same_extension_and_entry_menu_runs_a_key() {
        let tmp = tempfile::tempdir().unwrap();
        for n in ["a.rs", "b.rs", "c.txt"] {
            std::fs::write(tmp.path().join(n), "").unwrap();
        }
        let mut app = two_panels(tmp.path(), tmp.path());
        settle(&mut app);
        on(&mut app, "a.rs");
        with(&mut app, KeyCode::Char('+'), A.union(S));
        assert_eq!(app.panels[0].selection_info().0, 2);
        with(&mut app, KeyCode::Char('-'), A);
        assert_eq!(app.panels[0].selection_info().0, 0);
        // Shift+F10, down to Edit, Esc; then Delete (6th entry) opens the delete question
        with(&mut app, KeyCode::F(10), S);
        key(&mut app, KeyCode::Down);
        assert!(matches!(app.mode, Mode::EntryMenu(1)));
        for _ in 0..4 {
            key(&mut app, KeyCode::Down);
        }
        key(&mut app, KeyCode::Enter);
        assert!(matches!(app.mode, Mode::Confirm(Op::Delete, ..)));
    }
}
