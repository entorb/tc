//! Clipboard: copy paths, paste into the editor or the open prompt.

use super::{App, Connecting, FormRow, Mode, Xfer, link, paste_line};
use crate::{KeyCode, KeyEvent, KeyModifiers};
use tc_core::cmdline::LineEdit;
use tc_remote::Prompt;

impl App {
    /// Ctrl+Insert: paths of the selection or cursor entry to the system clipboard.
    pub(super) fn copy_paths(&mut self) {
        let panel = &self.panels[self.active];
        let paths = panel.targets();
        if !paths.is_empty() {
            let url = panel.remote().map_or("", |r| r.url());
            let lines: Vec<_> = paths
                .iter()
                .map(|p| format!("{url}{}", p.to_string_lossy()))
                .collect();
            self.copied = Some(lines.join("\n"));
        }
    }

    /// Pasted text: into the editor or the open prompt.
    pub fn on_paste(&mut self, text: String) {
        if let Some(input) = &mut self.input {
            return paste_line(&mut input.text, &text);
        }
        if matches!(&self.mode, Mode::Settings(_)) {
            return self.settings_paste(&text);
        }
        match &mut self.mode {
            Mode::Edit {
                editor,
                error: None,
            } => {
                let text = text.replace("\r\n", "\n");
                // still the line tc copied without a selection: above the cursor line, like VS Code
                if self.line_clip && text == self.clipboard {
                    editor.paste_lines(&text);
                } else {
                    editor.insert(&text, false);
                }
            }
            Mode::Cmd(l)
            | Mode::Transfer(_, _, l)
            | Mode::Mkdir(l)
            | Mode::PathEdit(l)
            | Mode::Link(link::LinkAsk { line: l, .. })
            | Mode::NewFile(l) => paste_line(l, &text),
            Mode::ConnEdit(f) => {
                if let Some(FormRow::Text(_, l)) = f.rows.get_mut(f.focus) {
                    paste_line(l, &text);
                }
            }
            Mode::BookmarkEdit(f) => {
                if let Some(l) = f.line_mut() {
                    paste_line(l, &text);
                }
            }
            Mode::Pack(f) => {
                if let Some(l) = f.line_mut() {
                    paste_line(l, &text);
                }
            }
            Mode::AgeKey(f) => {
                if let Some(l) = f.line_mut() {
                    paste_line(l, &text);
                }
            }
            Mode::Password(f) => {
                if let Some(l) = f.line_mut() {
                    paste_line(l, &text);
                }
            }
            Mode::Connecting(Connecting {
                ask: Some((Prompt::Password(_), l)),
                ..
            }) => paste_line(l, &text),
            Mode::FindForm(f) => f.paste(&text),
            Mode::MultiRename(f) => f.paste(&text),
            Mode::Xfer(Xfer {
                rename: Some(l), ..
            }) => paste_line(l, &text),
            _ => {
                // lines the app draws itself (list `/` filters, update interval): the empty key
                // runs their side effects (rows rebuild)
                if let Some(l) = self.typed_line() {
                    paste_line(l, &text);
                    self.on_key(KeyEvent::new(KeyCode::Null, KeyModifiers::NONE));
                }
            }
        }
    }

    /// Line typed into outside an egui text field, if one is open.
    fn typed_line(&mut self) -> Option<&mut LineEdit> {
        let f = match &mut self.mode {
            Mode::Top(p) => return p.every_edit.as_mut(),
            Mode::Found(f) => &mut f.filter,
            _ => &mut self.list_filter,
        };
        f.editing.then_some(&mut f.line)
    }
}
