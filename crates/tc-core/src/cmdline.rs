//! Command line: line editor, persistent history and shell command construction.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{Result, hotlist};

/// Oldest entries are dropped beyond this.
pub const MAX_HISTORY: usize = 500;

/// Single-line editor; `cur` is a byte offset on a char boundary.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LineEdit {
    pub text: String,
    pub cur: usize,
    /// Shown masked (password): the egui field must not edit it, the app does.
    pub secret: bool,
    /// History index being shown (`None`: the typed draft).
    browse: Option<usize>,
    draft: String,
}

impl From<String> for LineEdit {
    fn from(text: String) -> Self {
        Self {
            cur: text.len(),
            text,
            ..Self::default()
        }
    }
}

impl LineEdit {
    /// Take over text and cursor edited in the egui field.
    pub fn replace(&mut self, text: String, cur: usize) {
        self.cur = cur.min(text.len());
        self.text = text;
        self.browse = None;
    }

    pub fn insert(&mut self, c: char) {
        self.text.insert(self.cur, c);
        self.cur += c.len_utf8();
        self.browse = None;
    }

    pub fn backspace(&mut self) {
        if let Some(c) = self.text[..self.cur].chars().next_back() {
            self.cur -= c.len_utf8();
            self.text.remove(self.cur);
            self.browse = None;
        }
    }

    pub fn delete(&mut self) {
        if self.cur < self.text.len() {
            self.text.remove(self.cur);
            self.browse = None;
        }
    }

    pub fn left(&mut self) {
        if let Some(c) = self.text[..self.cur].chars().next_back() {
            self.cur -= c.len_utf8();
        }
    }

    pub fn right(&mut self) {
        if let Some(c) = self.text[self.cur..].chars().next() {
            self.cur += c.len_utf8();
        }
    }

    pub fn home(&mut self) {
        self.cur = 0;
    }

    /// Byte offset of the word boundary before (`forward` false) or after the cursor, words
    /// as in the editor: letters, digits, `_`.
    fn word_end(&self, forward: bool) -> usize {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        if forward {
            let rest = &self.text[self.cur..];
            let skip = rest.find(|c| !word(c)).unwrap_or(rest.len());
            let gap = rest[skip..].find(word).unwrap_or(rest.len() - skip);
            self.cur + skip + gap
        } else {
            let head = self.text[..self.cur].trim_end_matches(|c| !word(c));
            head.trim_end_matches(word).len()
        }
    }

    pub fn word_left(&mut self) {
        self.cur = self.word_end(false);
    }

    pub fn word_right(&mut self) {
        self.cur = self.word_end(true);
    }

    /// Delete to the word boundary before (`forward` false) or after the cursor.
    pub fn delete_word(&mut self, forward: bool) {
        let to = self.word_end(forward);
        let (lo, hi) = (to.min(self.cur), to.max(self.cur));
        self.text.replace_range(lo..hi, "");
        self.cur = lo;
        self.browse = None;
    }

    pub fn end(&mut self) {
        self.cur = self.text.len();
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Older history entry; the first call keeps the typed text as draft.
    pub fn prev(&mut self, hist: &[String]) {
        let i = match self.browse {
            None if hist.is_empty() => return,
            None => {
                self.draft = std::mem::take(&mut self.text);
                hist.len() - 1
            }
            Some(i) => i.saturating_sub(1),
        };
        self.show(hist, Some(i));
    }

    /// Newer history entry, then the draft again.
    pub fn next(&mut self, hist: &[String]) {
        match self.browse {
            None => {}
            Some(i) if i + 1 < hist.len() => self.show(hist, Some(i + 1)),
            Some(_) => self.show(hist, None),
        }
    }

    fn show(&mut self, hist: &[String], i: Option<usize>) {
        self.text = i.map_or_else(|| std::mem::take(&mut self.draft), |i| hist[i].clone());
        self.cur = self.text.len();
        self.browse = i;
    }
}

/// Add a command: empty ones and repeats of the last one are ignored.
pub fn push_history(hist: &mut Vec<String>, cmd: &str) {
    if cmd.is_empty() || hist.last().is_some_and(|l| l == cmd) {
        return;
    }
    hist.push(cmd.to_owned());
    let extra = hist.len().saturating_sub(MAX_HISTORY);
    hist.drain(..extra);
}

/// `tc/history` next to the hotlist file.
pub fn history_path() -> Option<PathBuf> {
    hotlist::default_path().map(|p| p.with_file_name("history"))
}

// shortcut: the hotlist helper stores lines as paths, commands with a newline cannot occur (single-line editor)
pub fn load_history(file: &Path) -> Result<Vec<String>> {
    let mut list: Vec<String> = hotlist::load(file)?
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let extra = list.len().saturating_sub(MAX_HISTORY);
    list.drain(..extra);
    Ok(list)
}

pub fn save_history(file: &Path, hist: &[String]) -> Result<()> {
    let list: Vec<PathBuf> = hist.iter().map(PathBuf::from).collect();
    hotlist::save(file, &list)
}

/// The platform shell running `cmd` in `dir`.
#[cfg(unix)]
pub fn shell_command(cmd: &str, dir: &Path) -> Command {
    let mut c = Command::new("sh");
    c.arg("-c").arg(cmd).current_dir(dir);
    c
}

#[cfg(windows)]
pub fn shell_command(cmd: &str, dir: &Path) -> Command {
    use std::os::windows::process::CommandExt;
    let mut c = Command::new("cmd");
    // raw: cmd.exe does its own parsing, MSVC-style quoting from `arg` would break quotes
    c.arg("/C").raw_arg(cmd).current_dir(dir);
    c
}

/// Terminal emulators tried in order when `$TERMINAL` is unset.
#[cfg(all(unix, not(target_os = "macos")))]
const TERMINALS: &[&str] = &[
    "x-terminal-emulator",
    "gnome-terminal",
    "konsole",
    "xfce4-terminal",
    "alacritty",
    "kitty",
    "xterm",
];

/// First candidate for which `exists` holds.
#[cfg(all(unix, not(target_os = "macos")))]
fn first_found<'a>(candidates: &[&'a str], exists: impl Fn(&str) -> bool) -> Option<&'a str> {
    candidates.iter().copied().find(|c| exists(c))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn on_path(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
}

/// The system terminal emulator opened in `dir`; `None` if none is installed.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn terminal_command(dir: &Path) -> Option<Command> {
    let env = std::env::var("TERMINAL").ok().filter(|t| !t.is_empty());
    let prog = match &env {
        Some(t) => t.as_str(),
        None => first_found(TERMINALS, on_path)?,
    };
    let mut c = Command::new(prog);
    c.current_dir(dir);
    Some(c)
}

#[cfg(target_os = "macos")]
pub fn terminal_command(dir: &Path) -> Option<Command> {
    let mut c = Command::new("open");
    c.args(["-a", "Terminal"]).arg(dir);
    Some(c)
}

#[cfg(windows)]
pub fn terminal_command(dir: &Path) -> Option<Command> {
    let mut c = Command::new("cmd");
    c.args(["/C", "start", "", "cmd"]).current_dir(dir);
    Some(c)
}

/// Logs, CSV / TSV and SQLite files: Enter opens tc's own viewer, not the default application.
pub fn views_internally(path: &Path) -> bool {
    const EXT: &[&str] = &["log", "csv", "tsv", "db", "sqlite", "sqlite3"];
    path.extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|e| EXT.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Media and office files: F3/F4 hand them to the desktop's default application, not the text viewer.
pub fn opens_externally(path: &Path) -> bool {
    const EXT: &[&str] = &[
        "mp3", "wav", "flac", "ogg", "m4a", "aac", "opus", "mp4", "mkv", "avi", "mov", "webm",
        "jpg", "jpeg", "png", "gif", "bmp", "webp", "tif", "tiff", "heic", "pdf", "doc", "docx",
        "odt", "xls", "xlsx", "ods", "ppt", "pptx", "odp",
    ];
    path.extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|e| EXT.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// F3 on media and office files: the host's quick preview (Quick Look on macOS, Photo Viewer
/// for images on Windows, else the default application).
#[cfg(target_os = "macos")]
pub fn view_command(path: &Path) -> Command {
    let mut c = Command::new("qlmanage");
    c.args(["-p"]).arg(path);
    c
}

#[cfg(windows)]
pub fn view_command(path: &Path) -> Command {
    let image = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "png" | "gif" | "bmp" | "tif" | "tiff"
            )
        });
    if !image {
        return open_command(path);
    }
    let mut c = Command::new("rundll32");
    c.arg("shimgvw.dll,ImageView_Fullscreen").arg(path);
    c
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn view_command(path: &Path) -> Command {
    open_command(path)
}

/// Open `path` with the desktop's default application.
#[cfg(target_os = "macos")]
pub fn open_command(path: &Path) -> Command {
    let mut c = Command::new("open");
    c.arg(path);
    c
}

#[cfg(windows)]
pub fn open_command(path: &Path) -> Command {
    let mut c = Command::new("cmd");
    c.args(["/C", "start", ""]).arg(path);
    c
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn open_command(path: &Path) -> Command {
    let mut c = Command::new("xdg-open");
    c.arg(path);
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_moves_and_deletes() {
        let mut l = LineEdit::from("ab_1, é x".to_owned());
        l.word_left();
        assert_eq!(&l.text[l.cur..], "x");
        l.word_left();
        assert_eq!(&l.text[l.cur..], "é x");
        l.word_left();
        assert_eq!(l.cur, 0);
        l.word_right();
        assert_eq!(&l.text[l.cur..], "é x");
        l.delete_word(false);
        assert_eq!((l.text.as_str(), l.cur), ("é x", 0));
        l.delete_word(true);
        assert_eq!((l.text.as_str(), l.cur), ("x", 0));
        l.end();
        l.delete_word(false);
        assert_eq!((l.text.as_str(), l.cur), ("", 0));
    }

    #[test]
    fn editing_with_multibyte() {
        let mut l = LineEdit::default();
        for c in "aäb".chars() {
            l.insert(c);
        }
        l.left();
        l.left();
        l.insert('x');
        assert_eq!(l.text, "axäb");
        l.delete();
        assert_eq!(l.text, "axb");
        l.backspace();
        assert_eq!(l.text, "ab");
        l.home();
        l.backspace();
        l.end();
        l.right();
        assert_eq!((l.text.as_str(), l.cur), ("ab", 2));
        l.clear();
        assert!(l.text.is_empty());
    }

    #[test]
    fn history_walk_keeps_draft() {
        let hist = vec!["one".to_owned(), "two".to_owned()];
        let mut l = LineEdit::default();
        l.insert('d');
        l.next(&hist);
        assert_eq!(l.text, "d");
        l.prev(&hist);
        assert_eq!(l.text, "two");
        l.prev(&hist);
        l.prev(&hist);
        assert_eq!(l.text, "one");
        l.next(&hist);
        l.next(&hist);
        assert_eq!(l.text, "d");
    }

    #[test]
    fn history_dedupe_bound_and_persist() {
        let mut h = Vec::new();
        for c in ["a", "a", "", "b", "a"] {
            push_history(&mut h, c);
        }
        assert_eq!(h, ["a", "b", "a"]);
        for i in 0..MAX_HISTORY + 5 {
            push_history(&mut h, &format!("c{i}"));
        }
        assert_eq!(h.len(), MAX_HISTORY);
        assert_eq!(h[0], "c5");
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("tc").join("history");
        assert!(load_history(&file).unwrap().is_empty());
        save_history(&file, &h).unwrap();
        assert_eq!(load_history(&file).unwrap(), h);
    }

    #[test]
    fn open_externally_or_internally_by_extension() {
        assert!(opens_externally(Path::new("a/Song.MP3")));
        assert!(opens_externally(Path::new("sheet.xlsx")));
        assert!(!opens_externally(Path::new("notes.txt")));
        assert!(!opens_externally(Path::new("noext")));
        assert!(views_internally(Path::new("a/app.LOG")));
        assert!(views_internally(Path::new("x.sqlite3")));
        assert!(!views_internally(Path::new("notes.txt")));
        assert!(!views_internally(Path::new("log")));
    }

    #[test]
    fn view_command_per_platform() {
        let c = view_command(Path::new("f.jpg"));
        let prog = if cfg!(windows) {
            "rundll32"
        } else if cfg!(target_os = "macos") {
            "qlmanage"
        } else {
            "xdg-open"
        };
        assert_eq!(c.get_program(), prog);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn first_found_takes_first_existing() {
        let have = |n: &str| n == "kitty" || n == "xterm";
        assert_eq!(first_found(TERMINALS, have), Some("kitty"));
        assert_eq!(first_found(TERMINALS, |_| false), None);
    }

    #[test]
    fn open_command_per_platform() {
        let c = open_command(Path::new("f.txt"));
        let prog = if cfg!(windows) {
            "cmd"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        assert_eq!(c.get_program(), prog);
        assert_eq!(LineEdit::from("äb".to_owned()).cur, 3);
    }

    #[test]
    fn shell_command_runs_in_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let c = shell_command("exit 3", tmp.path());
        assert_eq!(c.get_current_dir(), Some(tmp.path()));
        let (prog, flag) = if cfg!(windows) {
            ("cmd", "/C")
        } else {
            ("sh", "-c")
        };
        assert_eq!(c.get_program(), prog);
        assert_eq!(c.get_args().next().unwrap(), flag);
        #[cfg(unix)]
        assert_eq!(
            { c }.status().unwrap().code(),
            Some(3),
            "status is passed through"
        );
    }
}
