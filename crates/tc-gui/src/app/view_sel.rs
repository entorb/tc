//! Viewer: mouse selection of the shown text, Ctrl+C copies it.

use super::App;

impl App {
    /// Press (or drag, `extend`) on the viewer text at screen `row`, `col` (gutter excluded).
    pub fn view_select(&mut self, row: usize, col: usize, extend: bool) {
        let anchor = match self.view_sel {
            Some((a, _)) if extend => a,
            _ => (row, col),
        };
        self.view_sel = Some((anchor, (row, col)));
    }

    /// Selection ordered (start, end), end exclusive; None when empty.
    pub fn view_range(&self) -> Option<((usize, usize), (usize, usize))> {
        let (a, b) = self.view_sel?;
        (a != b).then(|| if a < b { (a, b) } else { (b, a) })
    }

    /// The selected text of the shown rows; a wrapped line's rows join without a newline.
    // shortcut: screen cells only (no selection past the window, unwrapped lines cut at its edge, wide chars off by one), upgrade to file offsets if needed
    pub(super) fn view_copy(&mut self) {
        let Some(((r0, c0), (r1, c1))) = self.view_range() else {
            return;
        };
        let mut out = String::new();
        for (r, (first, text)) in self.view_rows.iter().enumerate().take(r1 + 1).skip(r0) {
            if r > r0 && *first {
                out.push('\n');
            }
            let from = if r == r0 { c0 } else { 0 };
            let to = if r == r1 { c1 } else { usize::MAX };
            out.extend(text.chars().skip(from).take(to.saturating_sub(from)));
        }
        self.copied = Some(out);
    }
}

#[cfg(test)]
mod tests {
    use super::super::App;
    use crate::{KeyCode, KeyEvent, KeyModifiers};
    use tc_core::panel::Panel;

    #[test]
    fn drag_selects_rows_and_ctrl_c_copies() {
        let tmp = tempfile::tempdir().unwrap();
        let open = || Panel::open(tmp.path()).unwrap();
        let mut app = App::new(open(), open());
        app.view_rows = vec![
            (true, "hello world".into()),
            (true, "next line".into()),
            (false, "wrapped".into()),
        ];
        app.view_select(0, 6, false);
        app.view_select(2, 4, true);
        app.view_copy();
        let want = ["world", "next line"].join("\n") + "wrap";
        assert_eq!(app.copied.as_deref(), Some(want.as_str()));
        // dragged backwards: same text
        app.view_select(0, 8, false);
        app.view_select(0, 6, true);
        app.view_copy();
        assert_eq!(app.copied.as_deref(), Some("wo"));
        // a click without drag selects nothing
        app.copied = None;
        app.view_select(1, 2, false);
        app.view_copy();
        assert_eq!(app.copied, None);
        // other keys drop the selection
        app.view_select(1, 4, true);
        let path = tmp.path().join("f.txt");
        std::fs::write(&path, "abc\n").unwrap();
        app.open_viewer(path);
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.view_sel, None);
    }
}
