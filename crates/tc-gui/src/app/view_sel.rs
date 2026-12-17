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

    /// Double click on the viewer text: selects the word (or run of other chars) in that row.
    pub fn view_select_word(&mut self, row: usize, col: usize) {
        let Some((_, text)) = self.view_rows.get(row) else {
            return;
        };
        let chars: Vec<char> = text.chars().collect();
        let Some(at) = col
            .min(chars.len())
            .checked_sub(usize::from(col >= chars.len()))
        else {
            return;
        };
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let class = word(chars[at]);
        let start = chars[..at]
            .iter()
            .rposition(|&c| word(c) != class)
            .map_or(0, |i| i + 1);
        let end = chars[at..]
            .iter()
            .position(|&c| word(c) != class)
            .map_or(chars.len(), |i| at + i);
        self.view_sel = Some(((row, start), (row, end)));
    }

    /// Triple click on the viewer text: selects the shown rows of that line (wrapped rows too).
    pub fn view_select_line(&mut self, row: usize) {
        let rows = &self.view_rows;
        if row >= rows.len() {
            return;
        }
        let first = rows[..=row].iter().rposition(|r| r.0).unwrap_or(0);
        let last = rows[row + 1..]
            .iter()
            .position(|r| r.0)
            .map_or(rows.len(), |i| row + 1 + i)
            - 1;
        let len = rows[last].1.chars().count();
        self.view_sel = Some(((first, 0), (last, len)));
    }

    /// Selection ordered (start, end), end exclusive; None when empty.
    pub fn view_range(&self) -> Option<((usize, usize), (usize, usize))> {
        let (a, b) = self.view_sel?;
        (a != b).then(|| if a < b { (a, b) } else { (b, a) })
    }

    /// The selected text of the shown rows; a wrapped line's rows join without a newline.
    // shortcut: screen cells only (no selection past the window, unwrapped lines cut at its edge, wide chars off by one), upgrade to file offsets if needed
    pub(super) fn view_copy(&mut self) {
        if let Some(text) = self.view_text() {
            self.copied = Some(text);
        }
    }

    /// Selects all shown rows.
    pub fn view_select_all(&mut self) {
        if let Some((_, text)) = self.view_rows.last() {
            let end = (self.view_rows.len() - 1, text.chars().count());
            self.view_sel = Some(((0, 0), end));
        }
    }

    /// The selected shown text, see [`App::view_copy`].
    pub fn view_text(&self) -> Option<String> {
        let ((r0, c0), (r1, c1)) = self.view_range()?;
        let mut out = String::new();
        for (r, (first, text)) in self.view_rows.iter().enumerate().take(r1 + 1).skip(r0) {
            if r > r0 && *first {
                out.push('\n');
            }
            let from = if r == r0 { c0 } else { 0 };
            let to = if r == r1 { c1 } else { usize::MAX };
            out.extend(text.chars().skip(from).take(to.saturating_sub(from)));
        }
        Some(out)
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
        // double click: word or run of other chars; triple click: the line with its wrapped rows
        app.view_select_word(0, 2);
        app.view_copy();
        assert_eq!(app.copied.as_deref(), Some("hello"));
        app.view_select_word(0, 5);
        app.view_copy();
        assert_eq!(app.copied.as_deref(), Some(" "));
        app.view_select_word(2, 40);
        app.view_copy();
        assert_eq!(app.copied.as_deref(), Some("wrapped"));
        app.view_select_line(2);
        app.view_copy();
        assert_eq!(app.copied.as_deref(), Some("next linewrapped"));
        // other keys drop the selection
        app.view_select(1, 4, true);
        let path = tmp.path().join("f.txt");
        std::fs::write(&path, "abc\n").unwrap();
        app.open_viewer(path);
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.view_sel, None);
    }
}
