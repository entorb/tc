use super::super::tools::find::Found;

use super::super::{App, Filter, Mode, Step};

use crate::{KeyCode, KeyEvent, KeyModifiers};

use std::sync::Arc;
use std::sync::mpsc;

use tc_find as find;

use tc_core::panel::Panel;

use super::super::tests::{key, rows, two_panels, type_keys, type_text, wait, with};

// exec of a file this process just wrote can fail with ETXTBSY under parallel tests:
// run the system `sh` (on the script, or via a symlink) instead
#[cfg(unix)]
#[test]
fn spawn_editor_keeps_paths_with_spaces_as_single_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("target file.sh");
    std::fs::write(&script, "printf '%s' \"$0\" > \"$0.args\"\n").unwrap();
    let sh = std::path::Path::new("/bin/sh");
    let mut child = super::spawn_editor(sh, &script).unwrap();
    assert!(child.wait().unwrap().success());

    let mut marker = script.as_os_str().to_os_string();
    marker.push(".args");
    assert_eq!(
        std::fs::read_to_string(std::path::PathBuf::from(marker)).unwrap(),
        script.to_string_lossy()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn spawn_editor_keeps_non_utf8_executable_path() {
    use std::os::unix::ffi::OsStringExt;

    let dir = tempfile::tempdir().unwrap();
    let executable = dir
        .path()
        .join(std::ffi::OsString::from_vec(b"editor-\xff".to_vec()));
    std::os::unix::fs::symlink("/bin/sh", &executable).unwrap();
    let script = dir.path().join("ok.sh");
    std::fs::write(&script, "exit 0\n").unwrap();
    let mut child = super::spawn_editor(&executable, &script).unwrap();
    assert!(child.wait().unwrap().success());
}

/// `a.txt` with `text` open in the editor.
fn edit(text: &str) -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), text).unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    key(&mut app, KeyCode::Down); // skip ".."
    key(&mut app, KeyCode::F(4));
    wait(&mut app);
    assert!(matches!(app.mode, Mode::Edit { .. }));
    (dir, app)
}

fn asks_format(app: &App) -> bool {
    matches!(
        app.mode,
        Mode::AskSave {
            step: Step::Format { .. },
            ..
        }
    )
}

/// Another program touches `a.txt` in `dir`: a later mtime than the editor loaded.
fn touch_later(dir: &std::path::Path, secs: u64) {
    let t = std::time::SystemTime::now() + std::time::Duration::from_secs(secs);
    let f = std::fs::File::options().write(true).open(dir.join("a.txt"));
    f.unwrap().set_modified(t).unwrap();
}

fn asks_changed(app: &App, enc: bool, fmt: Option<bool>) -> bool {
    matches!(&app.mode, Mode::AskSave { step: Step::Changed { ask_encoding, format }, .. }
        if *ask_encoding == enc && *format == fmt)
}

/// A disk change during the save prompts asks once; overwriting goes on where it stopped,
/// without asking the answered questions again.
#[test]
fn save_conflict_keeps_answers_and_asks_again_only_on_a_new_change() {
    let (dir, mut app) = edit("hi  \n");
    key(&mut app, KeyCode::Char('x'));
    key(&mut app, KeyCode::F(2));
    assert!(asks_format(&app));
    touch_later(dir.path(), 5);
    key(&mut app, KeyCode::Char('a')); // as-is, then the change shows
    assert!(asks_changed(&app, false, Some(false)));
    key(&mut app, KeyCode::Char('y'));
    assert!(matches!(app.mode, Mode::Edit { error: None, .. }));
    let text = std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
    assert_eq!(text, "xhi  \n");
    // accepted, then changed again: asked again; y saves
    key(&mut app, KeyCode::Char('x'));
    touch_later(dir.path(), 10);
    key(&mut app, KeyCode::F(2));
    assert!(asks_changed(&app, true, None));
    key(&mut app, KeyCode::Char('y'));
    let text = std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
    assert_eq!(text.matches('x').count(), 2, "{text}");
}

#[test]
fn save_previews_formatting_then_formatted_as_is_or_cancel() {
    for (choice, want) in [
        (KeyCode::Char('f'), "xhi\n"),
        (KeyCode::Char('a'), "xhi  \r\n"),
        (KeyCode::Esc, "hi  \r\n"),
    ] {
        let (dir, mut app) = edit("hi  \r\n");
        key(&mut app, KeyCode::Char('x'));
        key(&mut app, KeyCode::F(2));
        assert!(asks_format(&app));
        let Mode::AskSave {
            step: Step::Format { preview, .. },
            ..
        } = &app.mode
        else {
            unreachable!()
        };
        assert_eq!(
            preview,
            "Line endings CRLF -> LF\n\n    1 - xhi··\n    1 + xhi"
        );
        key(&mut app, choice);
        // small local file: saved inline, no worker frame that would show the panels
        assert!(matches!(app.mode, Mode::Edit { error: None, .. }));
        let text = std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
        assert_eq!(text, want);
        // as-is and cancel drop the formatting from the buffer too
        let editor = app.mode.editor_mut().unwrap();
        editor.select_all();
        let buf = if choice == KeyCode::Char('f') {
            "xhi\n"
        } else {
            "xhi  \n"
        };
        assert_eq!(editor.copy().as_deref(), Some(buf));
    }
}

#[test]
fn save_without_formatting_changes_asks_nothing() {
    let (dir, mut app) = edit("hi\n");
    key(&mut app, KeyCode::Char('x'));
    key(&mut app, KeyCode::F(2));
    assert!(matches!(app.mode, Mode::Edit { error: None, .. }));
    let text = std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
    assert_eq!(text, "xhi\n");
}

#[test]
fn exit_saves_through_the_format_preview() {
    let (dir, mut app) = edit("hi  \r\n");
    key(&mut app, KeyCode::Char('x'));
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.mode, Mode::AskExit(_)));
    key(&mut app, KeyCode::Enter); // Enter = yes
    assert!(asks_format(&app));
    key(&mut app, KeyCode::Esc); // back to editing, nothing written
    assert!(matches!(app.mode, Mode::Edit { .. }));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "hi  \r\n"
    );
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Enter); // formatted
    wait(&mut app);
    assert!(matches!(app.mode, Mode::Normal));
    let text = std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
    assert_eq!(text, "xhi\n");
}

#[test]
fn large_file_asks_for_viewer() {
    let dir = tempfile::tempdir().unwrap();
    let f = std::fs::File::create(dir.path().join("big")).unwrap();
    f.set_len((1 << 30) + 1).unwrap();
    let mut app = App::new(
        Panel::open(dir.path()).unwrap(),
        Panel::open(dir.path()).unwrap(),
    );
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::F(4));
    assert!(matches!(app.mode, Mode::AskViewer { .. }));
    key(&mut app, KeyCode::Char('y'));
    assert!(matches!(app.mode, Mode::View { .. }));
    app.mode = Mode::Normal;
    key(&mut app, KeyCode::F(4));
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.mode, Mode::Normal));
}

/// Write `text` to `f` with a later modification time, as another program would.
fn write_later(f: &std::path::Path, text: &str, secs: u64) {
    std::fs::write(f, text).unwrap();
    let t = std::time::SystemTime::now() + std::time::Duration::from_secs(secs);
    let file = std::fs::File::options().write(true).open(f).unwrap();
    file.set_modified(t).unwrap();
}

/// Run the watch now instead of waiting a second.
fn watch(app: &mut App) {
    app.watch_at = std::time::Instant::now() - std::time::Duration::from_secs(2);
    app.tick();
}

#[test]
fn panels_follow_changes_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("b"), "").unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    key(&mut app, KeyCode::Down); // cursor on "b"
    watch(&mut app); // records the directory time
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(dir.path().join("a"), "").unwrap();
    watch(&mut app);
    while app.panels[0].entries().len() < 3 {
        app.tick();
    }
    assert_eq!(app.panels[0].current().unwrap().name, "b"); // cursor stays on its entry
}

#[test]
fn editor_and_viewer_follow_changes_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("a.txt");
    std::fs::write(&f, "one\n").unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::F(4));
    wait(&mut app);
    // no edits: read again silently
    write_later(&f, "two\n", 5);
    watch(&mut app);
    assert_eq!(rows(&mut app), ["two", ""]);
    // unsaved edits: asks once; n keeps mine
    key(&mut app, KeyCode::Char('x'));
    write_later(&f, "three\n", 10);
    watch(&mut app);
    assert!(matches!(
        app.mode,
        Mode::AskSave {
            step: Step::Changed { .. },
            ..
        }
    ));
    key(&mut app, KeyCode::Char('n'));
    watch(&mut app);
    assert!(matches!(app.mode, Mode::Edit { .. }));
    assert_eq!(rows(&mut app), ["xtwo", ""]);
    // F2 asks again; r reloads from disk
    key(&mut app, KeyCode::F(2));
    key(&mut app, KeyCode::Char('r'));
    assert_eq!(rows(&mut app), ["three", ""]);
    key(&mut app, KeyCode::Esc);
    // viewer: appended lines show up
    key(&mut app, KeyCode::F(3));
    write_later(&f, "three\nfour\n", 15);
    watch(&mut app);
    let Mode::View { view, .. } = &mut app.mode else {
        panic!("not in viewer")
    };
    assert_eq!(view.lines(5, 30).unwrap(), ["three", "four"]);
}

#[test]
fn editor_shift_up_down_selects() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "one\ntwo\nthree\n").unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::F(4));
    wait(&mut app);
    with(&mut app, KeyCode::Down, KeyModifiers::SHIFT);
    with(&mut app, KeyCode::Down, KeyModifiers::SHIFT);
    assert_eq!(
        app.mode.editor_mut().unwrap().copy().as_deref(),
        Some("one\ntwo\n")
    );
    with(&mut app, KeyCode::Up, KeyModifiers::SHIFT);
    assert_eq!(
        app.mode.editor_mut().unwrap().copy().as_deref(),
        Some("one\n")
    );
    key(&mut app, KeyCode::Down);
    assert_eq!(app.mode.editor_mut().unwrap().copy(), None);
    // Option+arrow (Alt) moves and deletes by word like Ctrl (macOS keeps Ctrl+arrow)
    with(&mut app, KeyCode::Right, KeyModifiers::ALT);
    assert_eq!(app.mode.editor_mut().unwrap().cursor, (3, 0));
    with(&mut app, KeyCode::Left, KeyModifiers::ALT);
    assert_eq!(app.mode.editor_mut().unwrap().cursor, (2, 0));
    with(&mut app, KeyCode::Delete, KeyModifiers::ALT);
    assert_eq!(rows(&mut app), ["one", "two", ""]);
}

#[test]
fn editor_replace_each_and_reload_warning() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("a.txt");
    std::fs::write(&f, "ab ab\nab\n").unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::F(4));
    wait(&mut app);
    with(&mut app, KeyCode::Char('r'), KeyModifiers::ALT);
    type_keys(&mut app, "ab");
    key(&mut app, KeyCode::Tab);
    type_keys(&mut app, "X");
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('y')); // first ab -> X
    key(&mut app, KeyCode::Char('n')); // second skipped
    key(&mut app, KeyCode::Char('a')); // rest
    assert!(app.replacing.is_none());
    let ed = app.mode.editor_mut().unwrap();
    assert_eq!(ed.visible(5, 9), ["X ab", "X", ""]);

    // someone else writes the file: saving asks first
    std::fs::write(&f, "other\n").unwrap();
    let t = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&f)
        .unwrap()
        .set_modified(t)
        .unwrap();
    key(&mut app, KeyCode::F(2));
    assert!(matches!(
        app.mode,
        Mode::AskSave {
            step: Step::Changed { .. },
            ..
        }
    ));
    key(&mut app, KeyCode::Char('n'));
    assert!(matches!(app.mode, Mode::Edit { .. }));
    key(&mut app, KeyCode::F(2));
    key(&mut app, KeyCode::Char('y'));
    wait(&mut app);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "X ab\nX\n");
}

/// F2 on any file (not only Markdown) trims trailing blanks and ends with a line break,
/// on disk and on screen.
#[test]
fn editor_save_trims_any_file() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("a.txt");
    std::fs::write(&f, "x  \ny \t\nz ").unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::F(4));
    wait(&mut app);
    key(&mut app, KeyCode::F(2));
    key(&mut app, KeyCode::Char('f')); // save formatted
    wait(&mut app);
    app.tick();
    assert_eq!(rows(&mut app), ["x", "y", "z", ""]);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "x\ny\nz\n");
}

/// VS Code keys: Ctrl+X without a selection cuts the line, Ctrl+V puts it above the cursor
/// line, Alt+Up/Down move lines, Alt+Shift+Down copies the line, Ctrl+Enter opens a line.
#[test]
fn editor_vscode_line_keys() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "one\ntwo\nthree\n").unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::F(4));
    wait(&mut app);
    with(&mut app, KeyCode::Char('x'), KeyModifiers::CONTROL);
    assert_eq!(rows(&mut app), ["two", "three", ""]);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Right);
    with(&mut app, KeyCode::Char('v'), KeyModifiers::CONTROL);
    assert_eq!(rows(&mut app), ["two", "one", "three", ""]);
    app.on_paste("one\r\n".into()); // the host paste event of the same line
    assert_eq!(rows(&mut app), ["two", "one", "one", "three", ""]);
    with(&mut app, KeyCode::Up, KeyModifiers::ALT);
    assert_eq!(rows(&mut app), ["two", "one", "three", "one", ""]);
    with(
        &mut app,
        KeyCode::Down,
        KeyModifiers::ALT | KeyModifiers::SHIFT,
    );
    let all = |app: &mut App| app.mode.editor_mut().unwrap().visible(20, 80);
    assert_eq!(all(&mut app), ["two", "one", "three", "three", "one", ""]);
    with(&mut app, KeyCode::Enter, KeyModifiers::CONTROL);
    type_keys(&mut app, "x");
    assert_eq!(
        all(&mut app),
        ["two", "one", "three", "three", "x", "one", ""]
    );
}

#[test]
fn editor_find_replace_undo_clipboard() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "one\ntwo one\n").unwrap();
    let mut app = App::new(
        Panel::open(dir.path()).unwrap(),
        Panel::open(dir.path()).unwrap(),
    );
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::F(4));
    wait(&mut app);

    key(&mut app, KeyCode::F(7));
    type_keys(&mut app, "(");
    key(&mut app, KeyCode::Enter);
    let err = app.search_form.as_ref().unwrap().error.as_deref();
    assert!(err.is_some_and(|e| !e.is_empty()));
    key(&mut app, KeyCode::Backspace);
    assert!(app.search_form.as_ref().unwrap().error.is_none());
    type_keys(&mut app, "ONE"); // smart case: uppercase is exact, no match
    key(&mut app, KeyCode::Enter);
    assert!(app.search_form.is_none());
    assert_eq!(app.note, "not found");
    key(&mut app, KeyCode::F(7));
    key(&mut app, KeyCode::Esc);
    assert!(app.search_form.is_none());
    key(&mut app, KeyCode::F(7));
    type_keys(&mut app, "one");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.mode.editor_mut().unwrap().cursor, (0, 0));
    with(&mut app, KeyCode::F(7), KeyModifiers::SHIFT); // next match
    assert_eq!(app.mode.editor_mut().unwrap().cursor, (1, 4));
    with(&mut app, KeyCode::F(7), KeyModifiers::SHIFT);
    assert_eq!(app.mode.editor_mut().unwrap().cursor, (0, 0));

    let ctrl =
        |app: &mut App, c| app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
    ctrl(&mut app, 'c'); // match is selected
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::End);
    ctrl(&mut app, 'v');
    assert_eq!(rows(&mut app), ["one", "two oneone", ""]);
    ctrl(&mut app, 'z');
    assert_eq!(rows(&mut app), ["one", "two one", ""]);

    with(&mut app, KeyCode::Char('r'), KeyModifiers::CONTROL);
    type_keys(&mut app, "o(n)e");
    key(&mut app, KeyCode::Tab);
    type_keys(&mut app, "[${1}]");
    assert!(app.search_form.is_some());
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.note, "2 replaced");
    assert_eq!(rows(&mut app), ["[n]", "two [n]", ""]);

    ctrl(&mut app, 'g');
    type_text(&mut app, "2");
    assert_eq!(app.mode.editor_mut().unwrap().cursor, (1, 0));
}

#[test]
fn editor_search_regex_groups_and_literal() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "ab a+b\n").unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::F(4));
    wait(&mut app);
    // regex on (default): groups are referenced in Replace with
    with(&mut app, KeyCode::Char('r'), KeyModifiers::CONTROL);
    type_keys(&mut app, "(a)(b)");
    key(&mut app, KeyCode::Tab);
    type_keys(&mut app, "$2$1");
    key(&mut app, KeyCode::Enter);
    assert_eq!(rows(&mut app)[0], "ba a+b");
    // regex off: Find and Replace with are plain text, `$0` included
    with(&mut app, KeyCode::Char('r'), KeyModifiers::CONTROL);
    type_keys(&mut app, "a+b");
    key(&mut app, KeyCode::Tab);
    type_keys(&mut app, "[$0]");
    for _ in 0..3 {
        key(&mut app, KeyCode::Tab); // Replace, Confirm each, Regex
    }
    key(&mut app, KeyCode::Char(' '));
    key(&mut app, KeyCode::Enter);
    assert_eq!(rows(&mut app)[0], "ba [$0]");
}

#[test]
fn search_dialog_f1_shows_regex_help() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "x\n").unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::F(3));
    key(&mut app, KeyCode::F(7));
    assert!(app.search_form.is_some());
    key(&mut app, KeyCode::F(1));
    assert!(app.help);
    assert_eq!(app.help_text().0, "Help: search");
    assert!(app.help_entries().iter().any(|(l, _)| l.contains("group")));
}

#[test]
fn viewer_next_prev_file() {
    let dir = tempfile::tempdir().unwrap();
    for n in ["a.txt", "b.png", "c.txt"] {
        std::fs::write(dir.path().join(n), "x").unwrap();
    }
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let mut app = App::new(
        Panel::open(dir.path()).unwrap(),
        Panel::open(dir.path()).unwrap(),
    );
    let a = app.panels[0]
        .entries()
        .iter()
        .position(|e| e.name == "a.txt")
        .unwrap();
    app.panels[0].set_cursor(a);
    key(&mut app, KeyCode::F(3));
    key(&mut app, KeyCode::Char('h'));
    let alt = |app: &mut App, code| with(app, code, KeyModifiers::ALT);
    let title = |app: &App| match &app.mode {
        Mode::View { title, view } => (title.clone(), view.hex()),
        _ => panic!("not in viewer"),
    };
    alt(&mut app, KeyCode::Right);
    assert!(title(&app).0.ends_with("c.txt") && title(&app).1);
    assert_eq!(app.panels[0].current().unwrap().name, "c.txt");
    alt(&mut app, KeyCode::Right);
    assert_eq!(app.note, "no next file");
    assert!(title(&app).0.ends_with("c.txt"));
    alt(&mut app, KeyCode::Left);
    assert!(title(&app).0.ends_with("a.txt"));
    alt(&mut app, KeyCode::Left);
    assert_eq!(app.note, "no previous file");

    // Ctrl+H is not the hex toggle
    with(&mut app, KeyCode::Char('h'), KeyModifiers::CONTROL);
    assert!(title(&app).1);

    app.open_viewer(dir.path().join("c.txt"));
    app.panels[0].set_cursor(a);
    alt(&mut app, KeyCode::Right);
    assert_eq!(app.note, "next / previous file: panel files only");

    // viewer opened from a dialog: panel cursor may match, still no stepping
    app.note.clear();
    app.panels[0].set_cursor(a);
    app.open_viewer(dir.path().join("a.txt"));
    app.found = Some(Found {
        list: Vec::new(),
        view: Vec::new(),
        filter: Filter::default(),
        sort: None,
        sel: 0,
        running: false,
        remote: false,
        error: Arc::default(),
        re: None,
        query: find::Query::default(),
        rx: mpsc::channel().1,
        cancel: Arc::default(),
        branch: false,
    });
    alt(&mut app, KeyCode::Right);
    assert_eq!(app.note, "next / previous file: panel files only");
}

#[test]
fn viewer_hex_goto_offset() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("f.bin"), [b'a'; 64]).unwrap();
    let mut app = App::new(
        Panel::open(dir.path()).unwrap(),
        Panel::open(dir.path()).unwrap(),
    );
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::F(3));
    key(&mut app, KeyCode::Char('h'));
    key(&mut app, KeyCode::Char('g'));
    type_text(&mut app, "0x20");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.mode_view_percent(), 50);
}

#[test]
fn viewer_search_and_goto() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "a\nb\nfoo\nc\nfoo\n").unwrap();
    let mut app = App::new(
        Panel::open(dir.path()).unwrap(),
        Panel::open(dir.path()).unwrap(),
    );
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::F(3));
    key(&mut app, KeyCode::Char('f')); // same as '/'
    type_text(&mut app, "foo");
    let top = |app: &mut App| match &mut app.mode {
        Mode::View { view, .. } => view.lines(1, 10).unwrap(),
        _ => panic!("not in viewer"),
    };
    assert_eq!(top(&mut app), ["foo"]);
    assert_eq!(app.mode_view_percent(), 28);
    key(&mut app, KeyCode::Char('n'));
    assert_eq!(app.mode_view_percent(), 71);
    key(&mut app, KeyCode::Char('n'));
    assert_eq!(app.note, "not found");
    key(&mut app, KeyCode::Char('N'));
    assert_eq!(app.mode_view_percent(), 28);
    key(&mut app, KeyCode::Char('g'));
    type_text(&mut app, "1");
    assert_eq!(app.mode_view_percent(), 0);
    key(&mut app, KeyCode::Char('g'));
    type_text(&mut app, "x%");
    assert!(app.input.as_ref().unwrap().error.is_some());
}

#[test]
fn viewer_f4_edits_at_top_line_and_shared_keys_work() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "a\nb\nFoo\nc\nfoo\n").unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::F(3));
    with(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    type_text(&mut app, "foo");
    assert_eq!(app.mode_view_percent(), 28);
    with(&mut app, KeyCode::F(7), KeyModifiers::SHIFT);
    assert_eq!(app.mode_view_percent(), 71);
    with(&mut app, KeyCode::Char('c'), KeyModifiers::ALT);
    assert_eq!(app.note, "case sensitive");
    with(&mut app, KeyCode::Char('g'), KeyModifiers::CONTROL);
    type_text(&mut app, "2");
    key(&mut app, KeyCode::F(4));
    wait(&mut app);
    assert_eq!(app.mode.editor_mut().unwrap().cursor.0, 1);
    // Ctrl+S saves like F2
    key(&mut app, KeyCode::Char('x'));
    with(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    wait(&mut app);
    assert!(std::fs::read_to_string(&file).unwrap().starts_with("a\nxb"));
}
