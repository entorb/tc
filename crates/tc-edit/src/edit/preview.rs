//! What save formatting changes, as a short line based preview.

use ropey::Rope;

use super::{Editor, Eol};

/// Columns shown of a preview line.
const WIDTH: usize = 100;

impl Editor {
    /// Applies the save formatting (Markdown blank lines, trailing blanks, final line break) as
    /// undo steps. Returns their count (`undo` that many to drop it) and a preview of at most `max`
    /// lines of what changes, CRLF -> LF included; empty when save would change nothing.
    pub fn format_for_save(&mut self, max: usize) -> (usize, Vec<String>) {
        // O(1): ropes share their nodes
        let before = self.rope.clone();
        let steps = usize::from(self.format_markdown()) + usize::from(self.tidy());
        (steps, preview(&before, &self.rope, self.eol, max))
    }
}

/// Notes on line ends, then changed lines (`-` old, `+` new, line numbers) with one line of
/// context; `…` between hunks, at most `max` diff lines.
fn preview(old: &Rope, new: &Rope, eol: Eol, max: usize) -> Vec<String> {
    let mut out = Out {
        max,
        ..Out::default()
    };
    // shortcut: greedy pairing, right for formatting (lines trimmed, blank lines added or
    // removed); a general edit would need a real diff (Myers)
    let (a, b) = (rows(old), rows(new));
    let (mut i, mut j) = (0, 0);
    while i < a || j < b {
        let x = (i < a).then(|| line(old, i));
        let y = (j < b).then(|| line(new, j));
        let (di, dj) = match (&x, &y) {
            (Some(x), Some(y)) if x == y => {
                out.same(j, y);
                (1, 1)
            }
            (Some(x), Some(y)) if trim(x) == y => {
                out.change(i, x, j, y);
                (1, 1)
            }
            (Some(x), y) if trim(x).is_empty() && y.as_ref().is_none_or(|y| !y.is_empty()) => {
                out.del(i, x);
                (1, 0)
            }
            (Some(x), None) => {
                out.del(i, x);
                (1, 0)
            }
            (x, Some(y)) if x.is_none() || y.is_empty() => {
                out.add(j, y);
                (0, 1)
            }
            (Some(x), Some(y)) => {
                out.change(i, x, j, y);
                (1, 1)
            }
            (None, _) => break,
        };
        (i, j) = (i + di, j + dj);
    }
    let mut notes = Vec::new();
    match eol {
        Eol::Lf => {}
        Eol::Crlf => notes.push("Line endings CRLF -> LF".to_owned()),
        Eol::Mixed => notes.push("Line endings mixed -> LF".to_owned()),
    }
    let n = old.len_chars();
    if n > 0 && old.char(n - 1) != '\n' && !trim(&line(old, a - 1)).is_empty() {
        notes.push("Line break added at the end".to_owned());
    }
    if out.more > 0 {
        out.lines.push(format!("… {} more lines", out.more));
    }
    if !notes.is_empty() && !out.lines.is_empty() {
        notes.push(String::new());
    }
    notes.extend(out.lines);
    notes
}

#[derive(Default)]
struct Out {
    lines: Vec<String>,
    max: usize,
    /// Lines past `max`.
    more: usize,
    /// Last unchanged line not shown yet: context before the next change.
    pending: Option<String>,
    /// Unchanged lines skipped before `pending`.
    skipped: bool,
    /// The next unchanged line is context after a change.
    after: bool,
}

impl Out {
    fn push(&mut self, s: String) {
        if self.lines.len() < self.max {
            self.lines.push(s);
        } else {
            self.more += 1;
        }
    }

    fn same(&mut self, j: usize, text: &str) {
        let row = format!("{:>5}   {}", j + 1, show(text));
        if self.after {
            self.push(row);
            self.after = false;
        } else {
            self.skipped |= self.pending.is_some();
            self.pending = Some(row);
        }
    }

    /// Context before a changed line.
    fn before(&mut self) {
        if self.skipped && (!self.lines.is_empty() || self.more > 0) {
            self.push("…".to_owned());
        }
        if let Some(p) = self.pending.take() {
            self.push(p);
        }
        self.skipped = false;
        self.after = true;
    }

    fn del(&mut self, i: usize, text: &str) {
        self.before();
        self.push(format!("{:>5} - {}", i + 1, show(text)));
    }

    fn add(&mut self, j: usize, text: &str) {
        self.before();
        self.push(format!("{:>5} + {}", j + 1, show(text)));
    }

    fn change(&mut self, i: usize, x: &str, j: usize, y: &str) {
        self.del(i, x);
        self.add(j, y);
    }
}

fn trim(s: &str) -> &str {
    s.trim_end_matches([' ', '\t'])
}

/// Lines with text: the empty row after a final line break does not count.
fn rows(r: &Rope) -> usize {
    let n = r.len_chars();
    r.len_lines() - usize::from(n == 0 || r.char(n - 1) == '\n')
}

fn line(r: &Rope, i: usize) -> String {
    let mut s: String = r.line(i).chunks().collect();
    if s.ends_with('\n') {
        s.pop();
    }
    s
}

/// Trailing blanks made visible (`·` space, `»` tab: in every UI font), cut to `WIDTH` chars.
fn show(s: &str) -> String {
    let body = trim(s);
    let tail = s[body.len()..]
        .chars()
        .map(|c| if c == '\t' { '»' } else { '·' });
    let mut out: String = body.chars().chain(tail).take(WIDTH).collect();
    if s.chars().count() > WIDTH {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Eol, Rope, preview};

    fn diff(old: &str, new: &str, eol: Eol) -> Vec<String> {
        preview(&Rope::from_str(old), &Rope::from_str(new), eol, 100)
    }

    #[test]
    fn no_change_is_empty() {
        assert!(diff("a\nb\n", "a\nb\n", Eol::Lf).is_empty());
        assert!(diff("", "", Eol::Lf).is_empty());
    }

    #[test]
    fn crlf_only_is_one_note() {
        assert_eq!(
            diff("a\nb\n", "a\nb\n", Eol::Crlf),
            ["Line endings CRLF -> LF"]
        );
    }

    #[test]
    fn mixed_changes_show_note_and_lines_with_context() {
        let old = "1\n2\n3 \n4\n5\n6\n7\t\n8";
        let new = "1\n2\n3\n4\n5\n6\n7\n8\n";
        assert_eq!(
            diff(old, new, Eol::Crlf),
            [
                "Line endings CRLF -> LF",
                "Line break added at the end",
                "",
                "    2   2",
                "    3 - 3·",
                "    3 + 3",
                "    4   4",
                "…",
                "    6   6",
                "    7 - 7»",
                "    7 + 7",
                "    8   8",
            ]
        );
    }

    #[test]
    fn blank_lines_added_and_removed() {
        // Markdown: blank line after the heading, run of blanks shrunk to one
        let d = diff("# T\ntext\n\n\n\nend\n", "# T\n\ntext\n\nend\n", Eol::Lf);
        assert_eq!(
            d,
            [
                "    1   # T",
                "    2 + ",
                "    3   text",
                "    4   ",
                "    4 - ",
                "    5 - ",
                "    5   end",
            ]
        );
    }

    #[test]
    fn capped_with_count_of_the_rest() {
        let d = preview(
            &Rope::from_str("a \nb \nc \n"),
            &Rope::from_str("a\nb\nc\n"),
            Eol::Lf,
            3,
        );
        assert_eq!(
            d,
            ["    1 - a·", "    1 + a", "    2 - b·", "… 3 more lines"]
        );
    }
}
