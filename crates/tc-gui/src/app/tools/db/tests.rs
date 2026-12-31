use crate::app::tests::{key, two_panels, type_keys, with};
use crate::app::{App, Mode};
use crate::{KeyCode, KeyModifiers};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// `t` (id, name) with 25 rows and view `v`.
fn fixture(dir: &Path) -> PathBuf {
    let p = dir.join("x.sqlite");
    let c = rusqlite::Connection::open(&p).unwrap();
    c.execute_batch(
        "CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT);
         CREATE VIEW v AS SELECT name FROM t WHERE id < 3;",
    )
    .unwrap();
    for i in 1..=25 {
        c.execute("INSERT INTO t(name) VALUES (?1)", [format!("n{i:02}")])
            .unwrap();
    }
    p
}

/// Ticks until the worker is idle.
fn pump(app: &mut App) {
    let start = Instant::now();
    loop {
        app.tick();
        match &app.mode {
            Mode::Db(v) if v.working() => {}
            _ => return,
        }
        assert!(start.elapsed() < Duration::from_secs(10), "worker hangs");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn open(dir: &Path) -> App {
    let mut app = two_panels(dir, dir);
    app.page = 10;
    app.open_viewer(fixture(dir));
    pump(&mut app);
    app
}

fn view(app: &App) -> &crate::app::DbView {
    match &app.mode {
        Mode::Db(v) => v,
        _ => panic!("not in the browser"),
    }
}

/// Text of the cursor row's first column.
fn first_cell(app: &App) -> String {
    let g = view(app).grid.as_ref().unwrap();
    crate::fmt::db_cell(g.cell(g.row, 0).unwrap()).0
}

#[test]
fn f3_opens_the_browser_and_navigates() {
    let d = tempfile::tempdir().unwrap();
    let mut app = open(d.path());
    let v = view(&app);
    assert_eq!(v.objects.len(), 2);
    assert_eq!(crate::fmt::db_object_row(v, 0)[2], "25");
    key(&mut app, KeyCode::Enter);
    pump(&mut app);
    assert_eq!(view(&app).grid.as_ref().unwrap().total, Some(25));
    assert_eq!(first_cell(&app), "1");
    key(&mut app, KeyCode::PageDown);
    key(&mut app, KeyCode::PageDown);
    pump(&mut app);
    assert_eq!(first_cell(&app), "21");
    key(&mut app, KeyCode::End);
    pump(&mut app);
    assert_eq!(first_cell(&app), "25");
    // sort by id, descending
    key(&mut app, KeyCode::F(6));
    key(&mut app, KeyCode::F(6));
    pump(&mut app);
    assert_eq!(first_cell(&app), "25");
    assert_eq!(view(&app).grid.as_ref().unwrap().row, 0);
    // Enter: the full value
    key(&mut app, KeyCode::Enter);
    pump(&mut app);
    assert_eq!(view(&app).text.as_ref().unwrap().lines, ["25"]);
    key(&mut app, KeyCode::Esc);
    assert!(view(&app).text.is_none());
    key(&mut app, KeyCode::Esc);
    assert!(view(&app).grid.is_none());
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.mode, Mode::Normal));
}

#[test]
fn filter_copy_and_schema() {
    let d = tempfile::tempdir().unwrap();
    let mut app = open(d.path());
    key(&mut app, KeyCode::Enter);
    pump(&mut app);
    type_keys(&mut app, "/N2");
    key(&mut app, KeyCode::Enter);
    pump(&mut app);
    let g = view(&app).grid.as_ref().unwrap();
    assert_eq!(g.total, Some(6));
    key(&mut app, KeyCode::Right);
    with(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    // the cell asked for is copied, not the one under the cursor when the answer comes
    key(&mut app, KeyCode::Left);
    pump(&mut app);
    assert_eq!(app.copied.as_deref(), Some("n20"));
    key(&mut app, KeyCode::Right);
    with(
        &mut app,
        KeyCode::Char('C'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    pump(&mut app);
    assert_eq!(app.copied.as_deref(), Some("20\tn20"));
    key(&mut app, KeyCode::F(3));
    pump(&mut app);
    let t = view(&app).text.as_ref().unwrap();
    assert!(t.lines[0].starts_with("CREATE TABLE t("), "{:?}", t.lines);
    key(&mut app, KeyCode::Esc);
    type_keys(&mut app, "/zzz");
    key(&mut app, KeyCode::Enter);
    pump(&mut app);
    assert_eq!(crate::fmt::db_status(view(&app)), "0 rows");
}

#[test]
fn long_value_copies_without_display_breaks() {
    let d = tempfile::tempdir().unwrap();
    let mut app = open(d.path());
    let long = "x".repeat(250);
    key(&mut app, KeyCode::F(2));
    type_keys(&mut app, &format!("SELECT '{long}'"));
    key(&mut app, KeyCode::Enter);
    pump(&mut app);
    key(&mut app, KeyCode::Enter);
    pump(&mut app);
    assert_eq!(view(&app).text.as_ref().unwrap().lines.len(), 3);
    with(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(app.copied.as_deref(), Some(long.as_str()));
}

#[test]
fn sql_prompt_runs_queries_and_shows_errors_inline() {
    let d = tempfile::tempdir().unwrap();
    let mut app = open(d.path());
    key(&mut app, KeyCode::F(2));
    assert!(app.input.is_some());
    type_keys(&mut app, "SELECT count(*) AS n FROM t");
    key(&mut app, KeyCode::Enter);
    pump(&mut app);
    assert_eq!(first_cell(&app), "25");
    key(&mut app, KeyCode::F(2));
    // the last statement is offered again
    assert_eq!(
        app.input.as_ref().unwrap().text.text,
        "SELECT count(*) AS n FROM t"
    );
    with(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL);
    type_keys(&mut app, "DELETE FROM t");
    key(&mut app, KeyCode::Enter);
    pump(&mut app);
    let v = view(&app);
    assert!(
        v.error
            .as_deref()
            .is_some_and(|e| e.contains("readonly") || e.contains("read-only"))
    );
    let c = rusqlite::Connection::open(d.path().join("x.sqlite")).unwrap();
    let n: i64 = c
        .query_row("SELECT count(*) FROM t", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 25);
}

#[test]
fn export_writes_csv_and_asks_before_replacing() {
    let d = tempfile::tempdir().unwrap();
    let mut app = open(d.path());
    key(&mut app, KeyCode::Enter);
    pump(&mut app);
    key(&mut app, KeyCode::F(5));
    let target = d.path().join("t.csv");
    assert_eq!(
        app.input.as_ref().unwrap().text.text,
        target.display().to_string()
    );
    key(&mut app, KeyCode::Enter);
    pump(&mut app);
    let text = std::fs::read_to_string(&target).unwrap();
    assert!(text.starts_with("id,name\r\n1,n01\r\n"), "{text}");
    assert_eq!(text.lines().count(), 26);
    std::fs::write(&target, "mine").unwrap();
    key(&mut app, KeyCode::F(5));
    key(&mut app, KeyCode::Enter);
    assert!(view(&app).overwrite.is_some());
    key(&mut app, KeyCode::Esc);
    pump(&mut app);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "mine");
    key(&mut app, KeyCode::F(5));
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('y'));
    pump(&mut app);
    assert!(
        std::fs::read_to_string(&target)
            .unwrap()
            .starts_with("id,name")
    );

    key(&mut app, KeyCode::F(5));
    let padded = format!(
        "{}{}  rows.csv\t ",
        d.path().display(),
        std::path::MAIN_SEPARATOR
    );
    app.set_line(padded, 0);
    key(&mut app, KeyCode::Enter);
    pump(&mut app);
    assert!(d.path().join("rows.csv").is_file());
    assert!(!d.path().join("  rows.csv\t ").exists());
}

#[test]
fn text_with_db_name_opens_the_viewer() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("notes.db");
    std::fs::write(&p, "plain text").unwrap();
    let mut app = two_panels(d.path(), d.path());
    app.open_viewer(p);
    assert!(matches!(app.mode, Mode::View { .. }));
}

#[test]
fn damaged_database_says_so() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("bad.db");
    let mut bytes = b"SQLite format 3\0".to_vec();
    bytes.resize(4096, 0xAB);
    std::fs::write(&p, bytes).unwrap();
    let mut app = two_panels(d.path(), d.path());
    app.open_viewer(p);
    assert!(matches!(&app.mode, Mode::Message(m) if m.contains("bad.db")));
}

#[test]
fn enter_opens_logs_tables_and_databases_in_tc() {
    let d = tempfile::tempdir().unwrap();
    fixture(d.path());
    for name in ["a.log", "b.CSV", "c.tsv"] {
        std::fs::write(d.path().join(name), "x,y\n").unwrap();
    }
    let mut app = two_panels(d.path(), d.path());
    for (name, db) in [
        ("a.log", false),
        ("b.CSV", false),
        ("c.tsv", false),
        ("x.sqlite", true),
    ] {
        assert!(app.panels[0].focus(std::ffi::OsStr::new(name)), "{name}");
        key(&mut app, KeyCode::Enter);
        assert_eq!(matches!(app.mode, Mode::Db(_)), db, "{name}");
        assert!(
            matches!(app.mode, Mode::View { .. } | Mode::Db(_)),
            "{name}"
        );
        app.mode = Mode::Normal;
    }
}
