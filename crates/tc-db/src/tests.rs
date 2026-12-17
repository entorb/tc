use super::{Cell, Db, Error, Full, Query, RAW_CAP, Worker, csv_line, hex_dump, is_sqlite, uri};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::{Duration, Instant};

/// `t` (id, name, data) with 30 rows, `a"b` with one, view `v`.
fn fixture(dir: &Path) -> PathBuf {
    let p = dir.join("x.db");
    let c = Connection::open(&p).unwrap();
    c.execute_batch(
        "CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT, data BLOB);
         CREATE INDEX t_name ON t(name);
         CREATE TABLE \"a\"\"b\"(x);
         INSERT INTO \"a\"\"b\" VALUES ('q');
         CREATE VIEW v AS SELECT id, name FROM t WHERE id <= 3;",
    )
    .unwrap();
    for i in 1..=30 {
        let name = if i == 7 {
            None
        } else {
            Some(format!("n{i:02}"))
        };
        c.execute(
            "INSERT INTO t VALUES (?1, ?2, x'00ff')",
            rusqlite::params![i, name],
        )
        .unwrap();
    }
    c.execute("INSERT INTO t VALUES (31, '50%_off', NULL)", [])
        .unwrap();
    p
}

fn texts(rows: &[Vec<Cell>], col: usize) -> Vec<String> {
    rows.iter()
        .map(|r| match &r[col] {
            Cell::Text(s, _) => s.clone(),
            Cell::Int(i) => i.to_string(),
            c => format!("{c:?}"),
        })
        .collect()
}

#[test]
fn detects_by_extension_and_header() {
    let d = tempfile::tempdir().unwrap();
    let db = fixture(d.path());
    assert!(is_sqlite(&db));
    let upper = d.path().join("y.SQLITE3");
    std::fs::copy(&db, &upper).unwrap();
    assert!(is_sqlite(&upper));
    let other_ext = d.path().join("x.bin");
    std::fs::copy(&db, &other_ext).unwrap();
    assert!(!is_sqlite(&other_ext));
    let text = d.path().join("t.db");
    std::fs::write(&text, "not a database at all").unwrap();
    assert!(!is_sqlite(&text));
    assert!(!is_sqlite(&d.path().join("missing.db")));
}

#[cfg(unix)]
#[test]
fn fifo_is_not_opened() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("f.db");
    let ok = std::process::Command::new("mkfifo")
        .arg(&p)
        .status()
        .unwrap();
    assert!(ok.success());
    assert!(!is_sqlite(&p));
}

#[test]
fn uri_encodes_special_bytes() {
    let u = uri(Path::new("/tmp/a b?#%.db"), true);
    if cfg!(windows) {
        assert!(u.starts_with("file:///"), "{u}");
    } else {
        assert_eq!(u, "file:///tmp/a%20b%3F%23%25.db?mode=ro&immutable=1");
    }
}

#[test]
fn opens_names_with_uri_characters() {
    let d = tempfile::tempdir().unwrap();
    // Windows forbids `?` in file names
    let name = if cfg!(windows) {
        "we ird #1%.sqlite"
    } else {
        "we?ird #1%.sqlite"
    };
    let p = d.path().join(name);
    std::fs::copy(fixture(d.path()), &p).unwrap();
    let db = Db::open(&p).unwrap();
    assert!(!db.snapshot);
    assert_eq!(db.objects().unwrap().len(), 3);
}

#[test]
fn lists_tables_then_views_and_schema() {
    let d = tempfile::tempdir().unwrap();
    let db = Db::open(&fixture(d.path())).unwrap();
    let objs = db.objects().unwrap();
    let names: Vec<_> = objs.iter().map(|o| (o.name.as_str(), o.view)).collect();
    assert_eq!(names, [("a\"b", false), ("t", false), ("v", true)]);
    let s = db.schema("t").unwrap();
    assert!(s.starts_with("CREATE TABLE t("), "{s}");
    assert!(s.contains("CREATE INDEX t_name"), "{s}");
}

#[test]
fn pages_filters_and_sorts() {
    let d = tempfile::tempdir().unwrap();
    let db = Db::open(&fixture(d.path())).unwrap();
    let mut q = Query::table("t");
    assert_eq!(db.count(&q).unwrap(), 31);
    let p = db.page(&q, 10, 5).unwrap();
    assert_eq!(p.columns, ["id", "name", "data"]);
    assert_eq!(texts(&p.rows, 0), ["11", "12", "13", "14", "15"]);
    assert_eq!(p.rows[0][2], Cell::Blob(2));
    assert_eq!(db.page(&q, 6, 1).unwrap().rows[0][1], Cell::Null);
    // `%` and `_` are literal; case-insensitive
    q.filter = "0%_".into();
    assert_eq!(db.count(&q).unwrap(), 1);
    q.filter = "N2".into();
    assert_eq!(db.count(&q).unwrap(), 10);
    q.sort = Some((0, true));
    assert_eq!(texts(&db.page(&q, 0, 2).unwrap().rows, 1), ["n29", "n28"]);
    // quoted name, view
    let p = db.page(&Query::table("a\"b"), 0, 10).unwrap();
    assert_eq!(texts(&p.rows, 0), ["q"]);
    assert_eq!(db.count(&Query::table("v")).unwrap(), 3);
}

#[test]
fn joins_with_duplicate_names_filter_and_sort() {
    let d = tempfile::tempdir().unwrap();
    let db = Db::open(&fixture(d.path())).unwrap();
    let mut q = Query::sql("SELECT a.id, b.id FROM t a JOIN t b ON b.id = a.id + 1;  ");
    q.filter = "30".into();
    q.sort = Some((1, false));
    let p = db.page(&q, 0, 10).unwrap();
    assert_eq!(p.columns, ["id", "id"]);
    assert_eq!(texts(&p.rows, 0), ["29", "30"]);
}

#[test]
fn pragma_runs_raw_and_errors_name_the_problem() {
    let d = tempfile::tempdir().unwrap();
    let db = Db::open(&fixture(d.path())).unwrap();
    let q = Query::sql("PRAGMA table_info(t)");
    let p = db.page(&q, 1, 10).unwrap();
    assert!(p.raw);
    assert_eq!(texts(&p.rows, 1), ["name", "data"]);
    assert_eq!(db.count(&q).unwrap(), 3);
    let e = db
        .page(&Query::sql("SELEC 1"), 0, 1)
        .unwrap_err()
        .to_string();
    assert!(e.contains("syntax error"), "{e}");
    // raw statements stop at the cap
    let many = Query::sql("PRAGMA compile_options");
    assert!(db.count(&many).unwrap() <= RAW_CAP as u64);
}

#[test]
fn writes_are_refused() {
    let d = tempfile::tempdir().unwrap();
    let path = fixture(d.path());
    let db = Db::open(&path).unwrap();
    for sql in [
        "INSERT INTO t(name) VALUES ('x')",
        "DELETE FROM t",
        "CREATE TEMP TABLE z(a)",
        "PRAGMA journal_mode=WAL",
    ] {
        let r = db.page(&Query::sql(sql), 0, 1);
        let fails = r.is_err() || db.count(&Query::table("t")).unwrap() == 31;
        assert!(fails, "{sql}");
    }
    assert_eq!(db.count(&Query::table("t")).unwrap(), 31);
    let new = d.path().join("new.db");
    let attach = format!("ATTACH '{}' AS n", new.display());
    assert!(db.page(&Query::sql(&attach), 0, 1).is_err());
    assert!(!new.exists());
}

#[test]
fn locked_file_opens_as_snapshot() {
    let d = tempfile::tempdir().unwrap();
    let path = fixture(d.path());
    let w = Connection::open(&path).unwrap();
    w.execute_batch("PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE; UPDATE t SET name='w';")
        .unwrap();
    let db = Db::open(&path).unwrap();
    assert!(db.snapshot);
    assert_eq!(db.count(&Query::table("t")).unwrap(), 31);
    drop(w);
}

#[test]
fn not_a_database_fails() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("x.db");
    std::fs::write(&p, vec![7u8; 4096]).unwrap();
    assert!(Db::open(&p).is_err());
}

#[test]
fn full_row_values_and_hex() {
    let d = tempfile::tempdir().unwrap();
    let path = fixture(d.path());
    let c = Connection::open(&path).unwrap();
    let long = "é".repeat(super::FULL_CAP + 5);
    c.execute("INSERT INTO t VALUES (99, ?1, NULL)", [&long])
        .unwrap();
    drop(c);
    let db = Db::open(&path).unwrap();
    let q = Query::table("t");
    let row = db.row(&q, 0).unwrap();
    assert_eq!(row[0], Full::Text("1".into(), false));
    assert_eq!(row[2], Full::Blob(vec![0, 255], false));
    assert_eq!(row[2].flat(), "00FF");
    let row = db.row(&q, 31).unwrap();
    let Full::Text(s, cut) = &row[1] else {
        panic!()
    };
    assert!(cut);
    assert_eq!(s.chars().count(), super::FULL_CAP);
    let Cell::Text(g, true) = &db.page(&q, 31, 1).unwrap().rows[0][1] else {
        panic!()
    };
    assert!(g.len() <= super::CELL_CAP && !g.ends_with('\u{FFFD}'));
    assert!(db.row(&q, 500).is_err());
    assert_eq!(
        hex_dump(b"AB\x00"),
        format!("00000000  41 42 00{}  AB.\n", "   ".repeat(13))
    );
}

#[test]
fn csv_quotes_fields() {
    let mut out = Vec::new();
    csv_line(&mut out, ["a", "b,c", "d\"e", "f\ng", ""].into_iter()).unwrap();
    assert_eq!(out, b"a,\"b,c\",\"d\"\"e\",\"f\ng\",\r\n");
}

#[test]
fn export_writes_filtered_rows_and_keeps_target_on_cancel() {
    let d = tempfile::tempdir().unwrap();
    let path = fixture(d.path());
    let db = Db::open(&path).unwrap();
    let out = d.path().join("out.csv");
    let mut q = Query::table("t");
    q.filter = "n0".into();
    let (p, no) = (AtomicU64::new(0), AtomicBool::new(false));
    db.export_csv(&q, &out, false, &p, &no).unwrap();
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.starts_with("id,name,data\r\n1,n01,00FF\r\n"), "{text}");
    assert_eq!(p.into_inner(), 8);
    std::fs::write(&out, "mine").unwrap();
    let r = db.export_csv(&q, &out, true, &AtomicU64::new(0), &AtomicBool::new(true));
    assert!(matches!(r, Err(Error::Cancelled)));
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "mine");
    // not approved: a file that appeared since the question stays
    assert!(
        db.export_csv(&q, &out, false, &AtomicU64::new(0), &no)
            .is_err()
    );
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "mine");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_ne!(mode(&out), 0o600, "a new export is not a 0600 temp file");
        std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o640)).unwrap();
        db.export_csv(&q, &out, true, &AtomicU64::new(0), &no)
            .unwrap();
        assert_eq!(mode(&out), 0o640, "overwrite keeps the target's mode");
    }
    assert!(
        db.export_csv(&q, &path, true, &AtomicU64::new(0), &no)
            .is_err()
    );
    assert!(Db::open(&path).is_ok());
    let left: Vec<_> = std::fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".tc-tmp-"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn worker_interrupts_a_slow_query() {
    let d = tempfile::tempdir().unwrap();
    let db = Db::open(&fixture(d.path())).unwrap();
    let mut w: Worker<super::Result<u64>> = Worker::spawn(db);
    let slow = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n LIMIT 1000000000) \
                SELECT max(i) FROM n";
    w.send(move |db| db.count(&Query::sql(slow)));
    assert!(w.busy());
    std::thread::sleep(Duration::from_millis(100));
    w.interrupt();
    let start = Instant::now();
    let r = loop {
        if let Some(r) = w.try_recv() {
            break r;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(r.unwrap_err().to_string().contains("interrupt"));
    assert!(!w.busy());
    w.send(|db| db.count(&Query::table("t")));
    let r = loop {
        if let Some(r) = w.try_recv() {
            break r;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(r.unwrap(), 31);
}
