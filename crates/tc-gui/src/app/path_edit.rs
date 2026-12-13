//! Panel path title: edit in place (Alt+D, click) and copy (Ctrl+Shift+C).

use super::{App, Mode, edit_key};
use crate::{KeyCode, KeyEvent};
use tc_core::cmdline::LineEdit;

impl App {
    /// Alt+D or a click on the title: the panel's path as an editable line; Enter goes there.
    pub fn path_edit_open(&mut self, i: usize) {
        if self.input.is_some() || !matches!(self.mode, Mode::Normal) {
            return;
        }
        self.active = i;
        let panel = &self.panels[i];
        if panel.archive().is_some() || panel.is_virtual() {
            self.mode = Mode::Message("Path edit: not inside an archive or found list.".into());
            return;
        }
        self.mode = Mode::PathEdit(LineEdit::from(panel.path().to_string_lossy().into_owned()));
    }

    /// Ctrl+Shift+C or the title's copy button: the panel's path (remote: with its URL).
    pub fn copy_dir_path(&mut self, i: usize) {
        self.copied = Some(self.panels[i].title());
    }

    pub(super) fn path_edit_key(&mut self, mut l: LineEdit, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {}
            KeyCode::Enter => {
                if l.text.is_empty() {
                    return;
                }
                let panel = &mut self.panels[self.active];
                let shown = panel.path().to_string_lossy();
                // unchanged: the native path, a non-UTF-8 name survives its lossy text
                let path = if l.text == shown {
                    panel.path().to_owned()
                } else if l.text.contains('\u{FFFD}') && shown.contains('\u{FFFD}') {
                    self.mode = Mode::Message(
                        "Path edit: names that are not UTF-8 cannot be typed.".into(),
                    );
                    return;
                } else {
                    // relative: from the shown directory, on its side (local or remote)
                    panel.path().join(&l.text)
                };
                if let Err(e) = panel.cd(path) {
                    self.mode = Mode::error(e.to_string());
                }
            }
            _ => {
                edit_key(&mut l, key);
                self.mode = Mode::PathEdit(l);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{App, Mode};
    use crate::{KeyCode, KeyEvent, KeyModifiers};
    use tc_core::panel::Panel;

    fn key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
        app.on_key(KeyEvent::new(code, mods));
        while app.panels[0].loading().is_some() {
            app.tick();
        }
    }

    #[test]
    fn alt_d_edits_path_and_enter_goes_there() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("sub")).unwrap();
        let open = || Panel::open(tmp.path()).unwrap();
        let mut app = App::new(open(), open());
        key(&mut app, KeyCode::Char('d'), KeyModifiers::ALT);
        let Mode::PathEdit(l) = &mut app.mode else {
            panic!("no path edit");
        };
        assert_eq!(l.text, tmp.path().to_string_lossy());
        l.text = "sub".into(); // relative to the shown directory
        key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(app.mode, Mode::Normal));
        assert_eq!(app.panels[0].path(), tmp.path().join("sub"));
        // a missing path errors and keeps the panel
        key(&mut app, KeyCode::Char('d'), KeyModifiers::ALT);
        let Mode::PathEdit(l) = &mut app.mode else {
            panic!("no path edit");
        };
        l.text = "missing".into();
        key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(app.mode, Mode::Message(_)));
        assert_eq!(app.panels[0].path(), tmp.path().join("sub"));
        app.mode = Mode::Normal;
        // whitespace is part of a name; unchanged text goes to the shown path
        std::fs::create_dir(tmp.path().join("sub").join(" sp")).unwrap();
        for text in [" sp", ""] {
            key(&mut app, KeyCode::Char('d'), KeyModifiers::ALT);
            if let Mode::PathEdit(l) = &mut app.mode
                && !text.is_empty()
            {
                l.text = text.into();
            }
            key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
            assert_eq!(app.panels[0].path(), tmp.path().join("sub").join(" sp"));
        }
        key(
            &mut app,
            KeyCode::Char('C'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        );
        let want = tmp.path().join("sub").join(" sp").display().to_string();
        assert_eq!(app.copied.as_deref(), Some(want.as_str()));
    }
}
