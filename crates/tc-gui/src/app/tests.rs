use super::menu::{
    AGE_OPEN_FOOTER, AGE_UNPACK_FOOTER, DB_FOOTER, EDIT_FOOTER, FIND_FORM_FOOTER, FORM_FOOTER,
    FOUND_FOOTER, Footer, PACK_FOOTER, PASSWORD_OPEN_FOOTER, PASSWORD_UNPACK_FOOTER, RENAME_FOOTER,
    SETTINGS_FOOTER, SYNC_FOOTER, VIEW_FOOTER,
};
use super::*;
use crate::KeyModifiers;
use crate::fmt;

pub(super) fn key(app: &mut App, code: KeyCode) {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
}

pub(super) fn two_panels(l: &Path, r: &Path) -> App {
    App::new(Panel::open(l).unwrap(), Panel::open(r).unwrap())
}

pub(super) fn with(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    app.on_key(KeyEvent::new(code, mods));
}

#[test]
fn set_caret_moves_cursor_by_chars_and_clamps_without_editing() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    key(&mut app, KeyCode::Char(':'));
    for c in "aé日b".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    let cur = |app: &App| match &app.mode {
        Mode::Cmd(l) => l.cur,
        _ => usize::MAX,
    };
    app.set_caret(2);
    assert_eq!(cur(&app), 3);
    app.set_caret(99);
    assert_eq!(cur(&app), "aé日b".len());
    app.set_caret(0);
    assert_eq!(cur(&app), 0);
}

#[test]
fn left_right_navigate_dirs_only() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("d")).unwrap();
    std::fs::write(dir.path().join("f"), "").unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    let name = |app: &App| app.panels[0].current().map(|e| e.name.clone());
    key(&mut app, KeyCode::Down); // "d"
    assert_eq!(name(&app), Some("d".into()));
    key(&mut app, KeyCode::Right);
    settle(&mut app);
    assert_eq!(app.panels[0].path(), dir.path().join("d"));
    key(&mut app, KeyCode::Left);
    settle(&mut app);
    assert_eq!(
        (app.panels[0].path(), name(&app)),
        (dir.path(), Some("d".into()))
    );
    key(&mut app, KeyCode::Down); // "f"
    key(&mut app, KeyCode::Right);
    settle(&mut app);
    assert_eq!(app.panels[0].path(), dir.path());
    assert!(matches!(app.mode, Mode::Normal));
}

#[test]
fn zoom_steps_and_clamps() {
    assert!((zoom_step(1.0, 1) - 1.1).abs() < 1e-6);
    assert!((zoom_step(0.5, -1) - 0.5).abs() < 1e-6);
    assert!((zoom_step(3.0, 1) - 3.0).abs() < 1e-6);
}

#[test]
fn prompt_edits_at_cursor_and_rename_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    key(&mut app, KeyCode::F(7));
    for c in "ac".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Char('b'));
    key(&mut app, KeyCode::Enter);
    settle(&mut app);
    assert!(dir.path().join("abc").is_dir());
    key(&mut app, KeyCode::Down);
    with(&mut app, KeyCode::F(6), KeyModifiers::SHIFT);
    with(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL);
    type_text(&mut app, "xyz");
    settle(&mut app);
    assert!(dir.path().join("xyz").is_dir() && !dir.path().join("abc").exists());
}

#[test]
fn space_on_dir_calculates_size() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("d/e")).unwrap();
    std::fs::write(dir.path().join("d/a"), "123").unwrap();
    std::fs::write(dir.path().join("d/e/b"), "45").unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    key(&mut app, KeyCode::Down); // "d"
    key(&mut app, KeyCode::Char(' '));
    while app.dir_job.is_some() {
        app.tick();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(app.panels[0].dir_size(&app.panels[0].entries()[1]), Some(5));
    assert_eq!(app.panels[0].selection_info(), (1, 5));
    // the right panel shows the same directory but was not asked
    assert_eq!(app.panels[1].dir_size(&app.panels[1].entries()[1]), None);
}

#[test]
fn create_prompts_trim_outer_filename_whitespace() {
    use tc_core::vfs::Remote as _;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(" dir")).unwrap();
    std::fs::write(dir.path().join("src.txt"), "body").unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    settle(&mut app);

    with(&mut app, KeyCode::F(3), KeyModifiers::SHIFT);
    let raw = " \t\u{2003}  note.txt \u{00a0} ";
    app.set_line(raw.into(), 0);
    key(&mut app, KeyCode::Enter);
    wait(&mut app);
    assert!(dir.path().join("note.txt").is_file());
    assert!(matches!(app.mode, Mode::Edit { .. }));
    assert_eq!(app.panels[0].current().unwrap().name, "note.txt");
    key(&mut app, KeyCode::Esc);

    key(&mut app, KeyCode::F(7));
    app.set_line(" \t  folder\u{2003}  ".into(), 0);
    key(&mut app, KeyCode::Enter);
    assert!(dir.path().join("folder").is_dir());
    assert_eq!(app.panels[0].current().unwrap().name, "folder");

    let src_row = app.panels[0]
        .entries()
        .iter()
        .position(|e| e.name == "src.txt")
        .unwrap();
    app.panels[0].set_cursor(src_row);
    key(&mut app, KeyCode::F(5));
    let parent = dir.path().join(" dir");
    let target = format!(
        "{}{}  copied.txt\t ",
        parent.display(),
        std::path::MAIN_SEPARATOR
    );
    app.set_line(target, 0);
    key(&mut app, KeyCode::Enter);
    wait(&mut app);
    assert_eq!(std::fs::read(parent.join("copied.txt")).unwrap(), b"body");
    assert!(!parent.join("  copied.txt\t ").exists());

    // Remote Shift+F3 and F7 trim before touching / mkdir.
    let mem = tc_core::vfs::mem::Mem::new();
    app.panels[1].open_remote(mem.clone(), "/".into()).unwrap();
    settle(&mut app);
    app.active = 1;
    with(&mut app, KeyCode::F(3), KeyModifiers::SHIFT);
    app.set_line("  remote.txt \u{2003}".into(), 0);
    key(&mut app, KeyCode::Enter);
    wait(&mut app);
    assert_eq!(mem.get("/remote.txt").unwrap(), b"");
    assert!(mem.get("/  remote.txt \u{2003}").is_none());
    key(&mut app, KeyCode::Esc);
    settle(&mut app);

    key(&mut app, KeyCode::F(7));
    app.set_line(" \t  rdir \u{2003} ".into(), 0);
    key(&mut app, KeyCode::Enter);
    wait(&mut app);
    settle(&mut app);
    assert!(mem.stat("/rdir").unwrap().is_some());
    assert!(mem.stat("/  rdir \u{2003}").unwrap().is_none());
}

#[test]
fn f10_quits_letters_start_quick_search() {
    let tmp = tempfile::tempdir().unwrap();
    for n in ["alpha", "quux"] {
        std::fs::write(tmp.path().join(n), "").unwrap();
    }
    let p = || Panel::open(tmp.path()).unwrap();
    let mut app = App::new(p(), p());
    key(&mut app, KeyCode::Char('q'));
    assert!(matches!(&app.mode, Mode::Search(t) if t == "q") && !app.quit);
    assert_eq!(app.panels[0].current().unwrap().name, "quux");
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('*')); // keys with a meaning keep it
    assert!(matches!(app.mode, Mode::Normal));
    key(&mut app, KeyCode::F(10));
    assert!(app.quit);
}

#[test]
fn footer_keys_are_documented_in_their_help() {
    let screens: [(&Footer, &[&str]); 17] = [
        (&DB_FOOTER, &[fmt::HELP_DB]),
        (&RENAME_FOOTER, &[fmt::HELP_RENAME]),
        (&FOOTER, &[fmt::HELP_MAIN]),
        (&VIEW_FOOTER, &[fmt::HELP_VIEW]),
        (&EDIT_FOOTER, &[fmt::HELP_EDIT]),
        (&FOUND_FOOTER, &[fmt::HELP_FOUND]),
        (&SYNC_FOOTER, &[fmt::HELP_SYNC]),
        (&FIND_FORM_FOOTER, &[fmt::HELP_FIND_FORM]),
        (&FORM_FOOTER, &[fmt::HELP_RENAME, fmt::HELP_PROPS]),
        (&PACK_FOOTER, &[fmt::HELP_PACK]),
        (&AGE_OPEN_FOOTER, &[fmt::HELP_AGE_KEY]),
        (&AGE_UNPACK_FOOTER, &[fmt::HELP_AGE_KEY]),
        (&PASSWORD_OPEN_FOOTER, &[fmt::HELP_PASSWORD]),
        (&PASSWORD_UNPACK_FOOTER, &[fmt::HELP_PASSWORD]),
        (&SETTINGS_FOOTER, &[fmt::HELP_SETTINGS]),
        (&NCDU_FOOTER, &[fmt::HELP_NCDU]),
        (&TOP_FOOTER, &[fmt::HELP_TOP]),
    ];
    for (footer, helps) in screens {
        // every screen: F1 help first, F10 close last (tool screens like sync: F9), F-keys only up to F12
        assert_eq!(footer.first().map(|f| f.1), Some(KeyCode::F(1)));
        assert_eq!(footer.last().map(|f| f.1), Some(KeyCode::F(10)));
        assert!(footer.iter().all(|f| !matches!(f.1, KeyCode::F(13..))));
        for &(label, ..) in footer {
            // F1 opens the help itself
            if label.starts_with("F1 ") {
                continue;
            }
            for help in helps {
                assert!(
                    !fmt::key_help(help, label).is_empty(),
                    "{label} missing in help"
                );
            }
        }
    }
}

const MOD_BARS: [ModBar; 5] = [
    ModBar::Shift,
    ModBar::Alt,
    ModBar::Ctrl,
    ModBar::AltShift,
    ModBar::CtrlShift,
];

/// Apps on screens with non-empty modifier bars: panels, viewer, editor, found results, Dir Size.
fn modifier_bar_apps(dir: &Path) -> Vec<App> {
    let file = dir.join("note.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    let open = || Panel::open(dir).unwrap();
    let on_file = |app: &mut App| {
        settle(app);
        let row = app.panels[0]
            .entries()
            .iter()
            .position(|e| e.name == "note.rs")
            .unwrap();
        app.panels[0].set_cursor(row);
    };

    let mut normal = App::new(open(), open());
    on_file(&mut normal);

    let mut view = App::new(open(), open());
    on_file(&mut view);
    key(&mut view, KeyCode::F(3));
    wait(&mut view);
    assert!(matches!(view.mode, Mode::View { .. }));

    let mut edit = App::new(open(), open());
    on_file(&mut edit);
    key(&mut edit, KeyCode::F(4));
    wait(&mut edit);
    assert!(matches!(edit.mode, Mode::Edit { .. }));

    let mut found = App::new(open(), open());
    with(&mut found, KeyCode::Char('f'), KeyModifiers::CONTROL);
    key(&mut found, KeyCode::Enter);
    assert!(matches!(found.mode, Mode::Found(_)));
    while matches!(&found.mode, Mode::Found(f) if f.running) {
        found.tick();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    let mut ncdu = App::new(open(), open());
    with(&mut ncdu, KeyCode::Char(' '), KeyModifiers::CONTROL);
    assert!(matches!(ncdu.mode, Mode::Ncdu(_)));
    while matches!(&ncdu.mode, Mode::Ncdu(s) if s.scanning()) {
        ncdu.tick();
    }

    vec![normal, view, edit, found, ncdu]
}

#[test]
fn modifier_footer_bars_are_documented_in_their_help() {
    let dir = tempfile::tempdir().unwrap();
    let apps = modifier_bar_apps(dir.path());
    // panel Shift + Alt + Ctrl + AltShift + CtrlShift (33), View (4), Edit (11), Found (4), Ncdu (1)
    let mut total = 0;
    for app in &apps {
        assert!(app.input.is_none() && app.search_form.is_none());
        assert_eq!(app.footer_bar(ModBar::Normal), app.footer_keys());
        assert!(app.footer_bar(ModBar::Other).is_empty());
        for bar in MOD_BARS {
            for &(label, ..) in app.footer_bar(bar) {
                total += 1;
                assert!(
                    !fmt::key_help(app.help_text().1, label).is_empty(),
                    "{label} ({bar:?}) missing in {}",
                    app.help_text().0
                );
            }
        }
    }
    assert_eq!(total, 33 + 4 + 11 + 4 + 1);

    let normal = &apps[0];
    assert_eq!(normal.footer_bar(ModBar::Shift).len(), 7);
    assert_eq!(normal.footer_bar(ModBar::Alt).len(), 10);
    assert_eq!(normal.footer_bar(ModBar::Ctrl).len(), 14);
    assert!(
        normal
            .footer_bar(ModBar::Shift)
            .iter()
            .all(|i| !matches!(i.1, KeyCode::F(1 | 7)))
    );
}

#[test]
fn modifier_footer_bars_hide_for_overlays_and_other_modes() {
    let dir = tempfile::tempdir().unwrap();
    let open = || Panel::open(dir.path()).unwrap();
    let mut app = App::new(open(), open());
    let mut all = MOD_BARS.to_vec();
    all.push(ModBar::Other);

    app.ask(Ask::Goto);
    assert!(app.input.is_some());
    for b in &all {
        assert!(app.footer_bar(*b).is_empty(), "input overlay: {b:?}");
    }
    app.input = None;

    app.open_search(false, false);
    assert!(app.search_form.is_some());
    for b in &all {
        assert!(app.footer_bar(*b).is_empty(), "search overlay: {b:?}");
    }
    app.search_form = None;

    // Dialogs / tools without curated bindings default to an empty row.
    app.mode = Mode::Message("info".into());
    for b in &all {
        assert!(app.footer_bar(*b).is_empty(), "dialog mode: {b:?}");
    }
}

#[test]
fn modifier_footer_enabled_uses_modifier_class() {
    use std::io::Write;
    let (left, right) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let zf = std::fs::File::create(left.path().join("a.zip")).unwrap();
    let mut z = tc_core_zip(zf);
    z.0.start_file("f.txt", z.1).unwrap();
    z.0.write_all(b"hi").unwrap();
    z.0.finish().unwrap();
    let mut app = App::new(
        Panel::open(left.path()).unwrap(),
        Panel::open(right.path()).unwrap(),
    );
    settle(&mut app);
    // Ctrl+F5 sorts (works in and out of archives), never a Copy/Move rule
    assert!(app.footer_enabled(KeyCode::F(5), KeyModifiers::CONTROL));
    assert!(app.footer_enabled(KeyCode::F(5), KeyModifiers::ALT));
    assert!(app.footer_enabled(KeyCode::F(6), KeyModifiers::ALT.union(KeyModifiers::SHIFT)));
    key(&mut app, KeyCode::Down); // a.zip
    key(&mut app, KeyCode::Enter);
    wait(&mut app);
    assert!(app.panels[0].archive().is_some());
    assert!(app.footer_enabled(KeyCode::F(5), KeyModifiers::CONTROL));
    assert!(app.footer_enabled(KeyCode::F(5), KeyModifiers::NONE)); // plain F5 -> right panel still local
    assert!(!app.footer_enabled(KeyCode::F(5), KeyModifiers::ALT)); // Alt+F5 pack refuses archive panel
    assert!(!app.footer_enabled(KeyCode::F(6), KeyModifiers::ALT));
    assert!(!app.footer_enabled(KeyCode::F(6), KeyModifiers::ALT.union(KeyModifiers::SHIFT)));
}

#[test]
fn command_line_runs_only_on_enter() {
    let tmp = tempfile::tempdir().unwrap();
    let p = || Panel::open(tmp.path()).unwrap();
    let mut app = App::new(p(), p());
    for c in ":ls".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    assert!(app.run.is_none() && !app.quit);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.run, Some(("ls".into(), tmp.path().to_owned(), None)));
    assert_eq!(app.history, ["ls"]);
    key(&mut app, KeyCode::Char(':'));
    key(&mut app, KeyCode::Up);
    assert!(matches!(&app.mode, Mode::Cmd(l) if l.text == "ls"));
    key(&mut app, KeyCode::Esc);
    app.run = None;
    key(&mut app, KeyCode::Char(':'));
    key(&mut app, KeyCode::Enter);
    assert!(app.run.is_none());
}

/// Finish workers and panel listings (a listing can outlast the 50 ms `LOAD_WAIT` on slow CI).
/// Stops at a dialog: `tick` polls panels only in Normal mode.
pub(super) fn settle(app: &mut App) {
    wait(app);
    let loading = |app: &App| {
        let tabs = app.tabs.iter().flatten();
        app.panels.iter().chain(tabs).any(|p| p.loading().is_some())
    };
    while matches!(app.mode, Mode::Normal) && loading(app) {
        app.tick();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

pub(super) fn type_keys(app: &mut App, text: &str) {
    text.chars().for_each(|c| key(app, KeyCode::Char(c)));
}

#[test]
fn archive_enter_view_copy_out_and_read_only() {
    use std::io::Write;
    let (left, right) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let file = std::fs::File::create(left.path().join("a.zip")).unwrap();
    let mut z = tc_core_zip(file);
    z.0.start_file("d/f.txt", z.1).unwrap();
    z.0.write_all(b"hello").unwrap();
    z.0.finish().unwrap();
    let mut app = App::new(
        Panel::open(left.path()).unwrap(),
        Panel::open(right.path()).unwrap(),
    );
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter); // opens a.zip
    wait(&mut app);
    assert!(app.panels[0].archive().is_some());
    key(&mut app, KeyCode::Down);
    let on = |app: &App, n: u8| app.footer_enabled(KeyCode::F(n), KeyModifiers::NONE);
    // cursor on directory d: nothing to view; archives are read-only
    assert!(!on(&app, 3) && !on(&app, 4) && !on(&app, 6) && !on(&app, 8) && on(&app, 5));
    key(&mut app, KeyCode::Enter); // d
    key(&mut app, KeyCode::Down);
    assert!(on(&app, 3) && !on(&app, 4));
    key(&mut app, KeyCode::F(3));
    wait(&mut app);
    assert!(matches!(app.mode, Mode::View { .. }) && app.view_tmp.is_some());
    key(&mut app, KeyCode::Esc);
    app.tick();
    assert!(app.view_tmp.is_none());
    key(&mut app, KeyCode::F(6));
    assert!(matches!(app.mode, Mode::Message(_)));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::F(5));
    key(&mut app, KeyCode::Enter);
    wait(&mut app);
    assert_eq!(std::fs::read(right.path().join("f.txt")).unwrap(), b"hello");
}

fn tc_core_zip(f: std::fs::File) -> (zip::ZipWriter<std::fs::File>, zip::write::SimpleFileOptions) {
    (
        zip::ZipWriter::new(f),
        zip::write::SimpleFileOptions::default(),
    )
}

pub(super) fn wait(app: &mut App) {
    while matches!(app.mode, Mode::Work(_))
        || matches!(&app.mode, Mode::Xfer(x) if x.ask.is_none() && x.error.is_none())
    {
        app.tick();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

pub(super) fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        key(app, KeyCode::Char(c));
    }
    key(app, KeyCode::Enter);
}

pub(super) fn rows(app: &mut App) -> Vec<String> {
    app.mode.editor_mut().unwrap().visible(5, 30)
}

#[test]
fn sync_browsing_follows_enter_and_parent_and_stops_when_missing() {
    let (l, r) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for d in [l.path(), r.path()] {
        std::fs::create_dir_all(d.join("a/sub")).unwrap();
    }
    std::fs::create_dir(l.path().join("only")).unwrap();
    let mut app = two_panels(l.path(), r.path());
    with(&mut app, KeyCode::Char('k'), KeyModifiers::CONTROL);
    assert!(app.sync_browse);
    key(&mut app, KeyCode::Down); // "a" (after "..")
    key(&mut app, KeyCode::Enter);
    settle(&mut app);
    assert_eq!(app.panels[0].path(), l.path().join("a"));
    assert_eq!(app.panels[1].path(), r.path().join("a"));
    key(&mut app, KeyCode::Backspace);
    settle(&mut app);
    assert_eq!(app.panels[0].path(), l.path());
    assert_eq!(app.panels[1].path(), r.path());
    // "only" is missing on the right: left goes, sync turns off
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    assert_eq!(app.panels[0].current().unwrap().name, "only");
    key(&mut app, KeyCode::Enter);
    assert!(!app.sync_browse && matches!(app.mode, Mode::Message(_)));
    key(&mut app, KeyCode::Esc);
    settle(&mut app);
    assert_eq!(app.panels[0].path(), l.path().join("only"));
    assert_eq!(app.panels[1].path(), r.path());
}

#[test]
fn dir_history_lists_newest_first_and_steps_there() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    let mut app = two_panels(tmp.path(), tmp.path());
    app.go(0, a.clone());
    settle(&mut app);
    app.go(0, b.clone());
    settle(&mut app);
    with(&mut app, KeyCode::Down, KeyModifiers::ALT);
    let Mode::DirHistory(rows, 0) = &app.mode else {
        panic!("no history list")
    };
    assert_eq!(rows[..2], [b.clone(), a.clone()]);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    settle(&mut app);
    assert_eq!(app.panels[0].path(), a);
    // a history step: forward still leads to b
    with(&mut app, KeyCode::Right, KeyModifiers::ALT);
    settle(&mut app);
    assert_eq!(app.panels[0].path(), b);
}

#[test]
fn delete_is_f8_and_ctrl_arrow_opens_cursor_dir_in_other_panel() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("d")).unwrap();
    let mut app = two_panels(tmp.path(), tmp.path());
    settle(&mut app);
    app.active = 1;
    let row = app.panels[1]
        .entries()
        .iter()
        .position(|e| e.name == "d")
        .unwrap();
    app.panels[1].set_cursor(row);
    // Ctrl+Right from the right panel points away from the left one: nothing
    with(&mut app, KeyCode::Right, KeyModifiers::CONTROL);
    settle(&mut app);
    assert_eq!(app.panels[0].path(), tmp.path());
    with(&mut app, KeyCode::Left, KeyModifiers::CONTROL);
    settle(&mut app);
    assert_eq!(app.panels[0].path(), tmp.path().join("d"));
    assert_eq!(app.active, 1);
    key(&mut app, KeyCode::Delete);
    assert!(matches!(app.mode, Mode::Confirm(Op::Delete, ..)));
}

#[test]
fn shift_up_down_marks_and_unmarks() {
    let tmp = tempfile::tempdir().unwrap();
    for f in ["a", "b", "c"] {
        std::fs::write(tmp.path().join(f), "").unwrap();
    }
    let mut app = two_panels(tmp.path(), tmp.path());
    key(&mut app, KeyCode::Down); // skip ".."
    let shift = |app: &mut App, code| with(app, code, KeyModifiers::SHIFT);
    shift(&mut app, KeyCode::Down);
    shift(&mut app, KeyCode::Down);
    assert_eq!(app.panels[0].selection_info().0, 2); // a, b
    shift(&mut app, KeyCode::Up); // c toggled on, back on b
    shift(&mut app, KeyCode::Up); // b off
    shift(&mut app, KeyCode::Up); // a off
    assert_eq!(app.panels[0].selection_info().0, 1); // only c
    assert_eq!(app.panels[0].current().unwrap().name, "..");
    // Shift+Home/End mark the range; again on a fully marked range unmark it
    key(&mut app, KeyCode::End); // on c (marked)
    shift(&mut app, KeyCode::Home); // a, b get marked too
    assert_eq!(app.panels[0].selection_info().0, 3);
    shift(&mut app, KeyCode::End); // from "..": all marked already
    assert_eq!(app.panels[0].selection_info().0, 0);
    shift(&mut app, KeyCode::Home); // from c: a, b, c again
    assert_eq!(app.panels[0].selection_info().0, 3);
    key(&mut app, KeyCode::End);
    // Shift+PgUp toggles each entry passed and stops at the top
    app.page = 10;
    shift(&mut app, KeyCode::PageUp); // c, b, a off, ".." stays unmarked
    assert_eq!(app.panels[0].selection_info().0, 0);
    assert_eq!(app.panels[0].cursor(), 0);
}

#[test]
fn quick_search_up_down_jump_between_matches() {
    let tmp = tempfile::tempdir().unwrap();
    for n in ["apple", "apricot", "banana", "a_b"] {
        std::fs::write(tmp.path().join(n), "").unwrap();
    }
    let p = || Panel::open(tmp.path()).unwrap();
    let mut app = App::new(p(), p());
    key(&mut app, KeyCode::Char('a'));
    assert_eq!(app.panels[0].current().unwrap().name, "a_b");
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    assert_eq!(app.panels[0].current().unwrap().name, "apricot");
    assert!(matches!(&app.mode, Mode::Search(t) if t == "a"));
    key(&mut app, KeyCode::Up);
    assert_eq!(app.panels[0].current().unwrap().name, "apple");
    // `_` extends the search instead of ending it
    key(&mut app, KeyCode::Char('_'));
    assert_eq!(app.panels[0].current().unwrap().name, "a_b");
    assert!(matches!(&app.mode, Mode::Search(t) if t == "a_"));
}

/// Idle panels redraw once a second, a finished tool screen rarely; a running worker is polled fast.
#[test]
fn idle_app_ticks_once_a_second() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = two_panels(dir.path(), dir.path());
    settle(&mut app);
    assert_eq!(app.tick_interval(), std::time::Duration::from_secs(1));
    with(&mut app, KeyCode::Char('p'), KeyModifiers::CONTROL);
    assert_eq!(app.tick_interval(), std::time::Duration::from_millis(100));
    key(&mut app, KeyCode::Esc);
    with(&mut app, KeyCode::Char(' '), KeyModifiers::CONTROL);
    assert_eq!(app.tick_interval(), std::time::Duration::from_millis(100));
    while matches!(&app.mode, Mode::Ncdu(s) if s.scanning()) {
        app.tick();
    }
    assert_eq!(app.tick_interval(), std::time::Duration::from_secs(60));
}

#[test]
fn ctrl_arrow_opens_archive_and_leaves_archive_to_parent_in_other_panel() {
    use std::io::Write;
    let (left, right) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let file = std::fs::File::create(left.path().join("a.zip")).unwrap();
    let mut z = tc_core_zip(file);
    z.0.start_file("d/f.txt", z.1).unwrap();
    z.0.write_all(b"hi").unwrap();
    z.0.finish().unwrap();

    let mut app = two_panels(left.path(), right.path());
    let mem = tc_core::vfs::mem::Mem::new();
    app.panels[1].open_remote(mem, "/".into()).unwrap();
    settle(&mut app);
    assert!(app.panels[1].remote().is_some());

    // Archive selected in left panel: Ctrl+Right opens it in the right panel and drops remote
    key(&mut app, KeyCode::Down); // a.zip
    with(&mut app, KeyCode::Right, KeyModifiers::CONTROL);
    wait(&mut app);
    assert_eq!(app.active, 0);
    assert!(app.panels[1].archive().is_some());
    assert!(app.panels[1].remote().is_none());

    // Inside archive root (cursor on ".."): Ctrl+Left opens parent OS dir in left panel
    app.active = 1;
    app.go(0, right.path().to_owned());
    settle(&mut app);
    assert_eq!(app.panels[1].current().unwrap().name, "..");
    with(&mut app, KeyCode::Left, KeyModifiers::CONTROL);
    settle(&mut app);
    assert_eq!(app.panels[0].path(), left.path());

    // Inside archive subfolder (cursor on ".." and on file): Ctrl+Left opens parent OS dir too
    key(&mut app, KeyCode::Down); // d
    key(&mut app, KeyCode::Enter);
    app.go(0, right.path().to_owned());
    settle(&mut app);
    with(&mut app, KeyCode::Left, KeyModifiers::CONTROL);
    settle(&mut app);
    assert_eq!(app.panels[0].path(), left.path());

    key(&mut app, KeyCode::Down); // f.txt
    app.go(0, right.path().to_owned());
    settle(&mut app);
    with(&mut app, KeyCode::Left, KeyModifiers::CONTROL);
    settle(&mut app);
    assert_eq!(app.panels[0].path(), left.path());

    // Archive selected in right panel: Ctrl+Left opens it in the left panel
    app.active = 1;
    app.go(1, left.path().to_owned());
    settle(&mut app);
    key(&mut app, KeyCode::Down); // a.zip
    with(&mut app, KeyCode::Left, KeyModifiers::CONTROL);
    wait(&mut app);
    assert_eq!(app.active, 1);
    assert!(app.panels[0].archive().is_some());
}

#[test]
fn shift_f3_creates_file_in_internal_editor_and_shift_f4_edits_externally() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("keep.txt"), "hello").unwrap();
    let zfile = std::fs::File::create(dir.path().join("a.zip")).unwrap();
    let mut z = tc_core_zip(zfile);
    z.0.start_file("x.txt", z.1).unwrap();
    z.0.write_all(b"x").unwrap();
    z.0.finish().unwrap();

    let mut app = two_panels(dir.path(), dir.path());
    app.editor = PathBuf::new();
    settle(&mut app);

    // Shift+F3 prompts with an empty name and opens the created file in the internal editor
    with(&mut app, KeyCode::F(3), KeyModifiers::SHIFT);
    assert!(matches!(&app.mode, Mode::NewFile(l) if l.text.is_empty()));
    type_text(&mut app, "created.txt");
    wait(&mut app);
    assert!(dir.path().join("created.txt").is_file());
    assert!(matches!(app.mode, Mode::Edit { .. }));
    assert_eq!(app.panels[0].current().unwrap().name, "created.txt");
    key(&mut app, KeyCode::Esc);

    // Shift+F3 with an existing file name never truncates it
    with(&mut app, KeyCode::F(3), KeyModifiers::SHIFT);
    type_text(&mut app, "keep.txt");
    wait(&mut app);
    assert!(matches!(app.mode, Mode::Edit { .. }));
    assert_eq!(rows(&mut app), ["hello"]);
    key(&mut app, KeyCode::Esc);

    // Shift+F4 on ".." does nothing; on a file calls external_edit directly (empty editor -> Settings)
    app.panels[0].set_cursor(0);
    with(&mut app, KeyCode::F(4), KeyModifiers::SHIFT);
    assert!(matches!(app.mode, Mode::Normal));
    let keep_row = app.panels[0]
        .entries()
        .iter()
        .position(|e| e.name == "keep.txt")
        .unwrap();
    app.panels[0].set_cursor(keep_row);
    with(&mut app, KeyCode::F(4), KeyModifiers::SHIFT);
    assert!(matches!(app.mode, Mode::Settings(_)));
    key(&mut app, KeyCode::Esc);

    // Archive: both Shift+F3 and Shift+F4 report read-only
    let zip_row = app.panels[0]
        .entries()
        .iter()
        .position(|e| e.name == "a.zip")
        .unwrap();
    app.panels[0].set_cursor(zip_row);
    key(&mut app, KeyCode::Enter);
    wait(&mut app);
    for f in [3, 4] {
        with(&mut app, KeyCode::F(f), KeyModifiers::SHIFT);
        assert!(matches!(&app.mode, Mode::Message(m) if m == READ_ONLY));
        key(&mut app, KeyCode::Esc);
    }

    // Remote: Shift+F4 still reports remote-only; Shift+F3 touches remotely and opens the editor
    let mem = tc_core::vfs::mem::Mem::new();
    mem.put("/keep.txt", b"hi\n");
    app.panels[1].open_remote(mem.clone(), "/".into()).unwrap();
    settle(&mut app);
    app.active = 1;
    with(&mut app, KeyCode::F(4), KeyModifiers::SHIFT);
    assert!(matches!(&app.mode, Mode::Message(m) if m == REMOTE));
    key(&mut app, KeyCode::Esc);

    with(&mut app, KeyCode::F(3), KeyModifiers::SHIFT);
    assert!(matches!(&app.mode, Mode::NewFile(l) if l.text.is_empty()));
    type_text(&mut app, "created.txt");
    wait(&mut app);
    assert!(matches!(app.mode, Mode::Edit { .. }));
    assert_eq!(mem.get("/created.txt").unwrap(), b"");
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.mode, Mode::Normal));
    app.tick();
    settle(&mut app);
    assert!(app.edit_remote.is_none());
    assert!(
        app.panels[1]
            .entries()
            .iter()
            .any(|e| e.name == "created.txt")
    );

    // Existing remote file opened without truncating; save uploads back to the remote
    with(&mut app, KeyCode::F(3), KeyModifiers::SHIFT);
    type_text(&mut app, "keep.txt");
    wait(&mut app);
    assert!(matches!(app.mode, Mode::Edit { .. }));
    assert_eq!(rows(&mut app), ["hi", ""]);
    key(&mut app, KeyCode::Char('!'));
    key(&mut app, KeyCode::F(2));
    wait(&mut app);
    assert!(matches!(app.mode, Mode::Edit { error: None, .. }));
    assert_eq!(mem.get("/keep.txt").unwrap(), b"!hi\n");
    key(&mut app, KeyCode::Esc);
    settle(&mut app);

    // Invalid path name rejected: error popup, nothing written outside the directory
    with(&mut app, KeyCode::F(3), KeyModifiers::SHIFT);
    type_text(&mut app, "sub/escape.txt");
    wait(&mut app);
    assert!(matches!(&app.mode, Mode::Message(m) if m.contains("invalid name")));
    assert_eq!(mem.paths(), ["/", "/created.txt", "/keep.txt"]);
    key(&mut app, KeyCode::Esc);
}

#[test]
fn shift_f3_remote_validates_name_before_stat_and_existing_dir_is_silent() {
    let local = tempfile::tempdir().unwrap();
    let mem = tc_core::vfs::mem::Mem::new();
    mem.dir("/work");
    mem.dir("/work/sub");
    mem.put("/work/sub/keep.txt", b"nested\n");
    mem.put("/work/valid.txt", b"valid\n");
    mem.put("/outside.txt", b"outside\n");
    let mut app = two_panels(local.path(), local.path());
    app.panels[0]
        .open_remote(mem.clone(), "/work".into())
        .unwrap();
    settle(&mut app);

    // Existing directory name: silent abort to Normal, no error popup, no edit_remote left
    with(&mut app, KeyCode::F(3), KeyModifiers::SHIFT);
    type_text(&mut app, "sub");
    wait(&mut app);
    assert!(matches!(app.mode, Mode::Normal));
    assert!(app.edit_remote.is_none());
    settle(&mut app);

    // Existing nested or absolute target: rejected before stat, never opened
    for name in ["sub/keep.txt", "/outside.txt"] {
        with(&mut app, KeyCode::F(3), KeyModifiers::SHIFT);
        type_text(&mut app, name);
        wait(&mut app);
        assert!(
            matches!(&app.mode, Mode::Message(m) if m.contains("invalid name")),
            "{name}"
        );
        key(&mut app, KeyCode::Esc);
        assert!(matches!(app.mode, Mode::Normal));
    }

    // Valid existing single-component name still opens
    with(&mut app, KeyCode::F(3), KeyModifiers::SHIFT);
    type_text(&mut app, "valid.txt");
    wait(&mut app);
    assert!(matches!(app.mode, Mode::Edit { .. }));
    assert_eq!(rows(&mut app), ["valid", ""]);
    assert_eq!(mem.get("/outside.txt").unwrap(), b"outside\n");
}

#[test]
fn office_zip_color_entry_opened_by_right_and_other_ctrl_arrow_not_enter() {
    use std::io::Write;
    let (left, right) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let f = std::fs::File::create(left.path().join("Report.docx")).unwrap();
    let mut z = zip::ZipWriter::new(f);
    let o = zip::write::SimpleFileOptions::default();
    z.start_file("word/document.xml", o).unwrap();
    z.write_all(b"<xml>office body</xml>").unwrap();
    z.finish().unwrap();

    let mut app = two_panels(left.path(), right.path());
    settle(&mut app);
    cursor_on_office(&mut app, "Report.docx");
    {
        let p = &app.panels[0];
        let e = p.current().unwrap();
        assert!(p.browses_archive(e), "office zip should be browsable");
    }
    // Enter / default_open still hands office file to external app (not archive panel)
    assert_eq!(
        app.default_open()
            .map(|p| p.file_name().unwrap().to_owned()),
        Some("Report.docx".into())
    );

    // Right browses archive contents in panel
    key(&mut app, KeyCode::Right);
    wait(&mut app);
    assert!(
        app.panels[0].archive().is_some(),
        "Right did not open docx zip"
    );
    assert!(app.panels[0].entries().iter().any(|e| e.name == "word"));

    // leave archive back to real folder, then Ctrl+Right opens docx in other panel
    app.go(0, left.path().to_owned());
    settle(&mut app);
    cursor_on_office(&mut app, "Report.docx");
    with(&mut app, KeyCode::Right, KeyModifiers::CONTROL);
    wait(&mut app);
    assert!(
        app.panels[1].archive().is_some(),
        "Ctrl+Right did not open docx in other panel"
    );
}

fn cursor_on_office(app: &mut App, name: &str) {
    app.panels[app.active].reload().unwrap();
    settle(app);
    let row = app.panels[app.active]
        .entries()
        .iter()
        .position(|e| e.name == name)
        .unwrap();
    app.panels[app.active].set_cursor(row);
}
