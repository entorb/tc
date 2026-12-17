//! Read-only SQLite browsing for the F3 viewer: detect, open (read-only, a snapshot when the
//! file is locked), list tables and views, page through rows of a table or a query with
//! filter and sort, fetch full values, export CSV. Queries run on a [`Worker`] thread.

use std::fmt::Write as _;
use std::fs;
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread;

use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, ErrorCode, InterruptHandle, OpenFlags, params_from_iter};

/// Text longer than this is cut in the grid (bytes).
const CELL_CAP: usize = 1024;
/// Longest value fetched for the detail view, copy and nothing else (chars or bytes).
const FULL_CAP: usize = 1024 * 1024;
/// Rows a statement that cannot be wrapped (PRAGMA, EXPLAIN) yields at most.
pub const RAW_CAP: usize = 10_000;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Sql(#[from] rusqlite::Error),
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Msg(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// File name says SQLite and the header agrees; pipes and devices are never opened.
pub fn is_sqlite(path: &Path) -> bool {
    const EXT: &[&str] = &["sqlite", "sqlite3", "db"];
    let ext_ok = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|e| EXT.iter().any(|x| e.eq_ignore_ascii_case(x)));
    let mut head = [0u8; 16];
    ext_ok
        && tc_core::ops::open_regular(path)
            .and_then(|mut f| f.read_exact(&mut head))
            .is_ok()
        && &head == b"SQLite format 3\0"
}

/// `file:` URI of `path` with `mode=ro` (and `immutable=1`): any byte outside the plain set
/// is percent-encoded, so `?`, `#`, `%` and non-UTF-8 names survive.
fn uri(path: &Path, immutable: bool) -> String {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    #[cfg(unix)]
    let bytes = std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str()).to_vec();
    #[cfg(not(unix))]
    let bytes = path.to_string_lossy().replace('\\', "/").into_bytes();
    // `file:///a`, `file:///C:/a`, UNC `file:////server/share/a`
    let mut s = String::from("file://");
    if bytes.first() != Some(&b'/') {
        s.push('/');
    }
    for b in bytes {
        if b.is_ascii_alphanumeric() || b"-._~/:".contains(&b) {
            s.push(char::from(b));
        } else {
            let _ = write!(s, "%{b:02X}");
        }
    }
    s.push_str("?mode=ro");
    if immutable {
        s.push_str("&immutable=1");
    }
    s
}

/// Double-quoted SQL identifier.
fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// What a grid shows: a table or view, or the user's own statement.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Table(String),
    Sql(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Query {
    pub source: Source,
    /// Rows where any column contains this (ASCII case-insensitive); empty: all rows.
    pub filter: String,
    /// Column index and descending.
    pub sort: Option<(usize, bool)>,
}

impl Query {
    pub fn table(name: &str) -> Self {
        Self {
            source: Source::Table(name.to_owned()),
            filter: String::new(),
            sort: None,
        }
    }

    pub fn sql(text: &str) -> Self {
        Self {
            source: Source::Sql(text.to_owned()),
            filter: String::new(),
            sort: None,
        }
    }

    fn base(&self) -> String {
        match &self.source {
            Source::Table(name) => format!("SELECT * FROM {}", ident(name)),
            Source::Sql(s) => s
                .trim_end_matches(|c: char| c == ';' || c.is_whitespace())
                .trim()
                .to_owned(),
        }
    }

    /// `LIKE` pattern of the filter: `%`, `_` and `\` match literally.
    fn pattern(&self) -> Option<Value> {
        (!self.filter.is_empty()).then(|| {
            let mut p = String::from("%");
            for c in self.filter.chars() {
                if matches!(c, '%' | '_' | '\\') {
                    p.push('\\');
                }
                p.push(c);
            }
            p.push('%');
            Value::Text(p)
        })
    }
}

/// One grid value: long text cut, blobs by size only.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Null,
    Int(i64),
    Real(f64),
    /// Text and whether it was cut.
    Text(String, bool),
    Blob(usize),
}

impl Cell {
    fn from_ref(v: ValueRef) -> Self {
        match v {
            ValueRef::Null => Self::Null,
            ValueRef::Integer(i) => Self::Int(i),
            ValueRef::Real(f) => Self::Real(f),
            ValueRef::Text(b) => {
                let cut = b.len() > CELL_CAP;
                let mut s = String::from_utf8_lossy(&b[..b.len().min(CELL_CAP)]).into_owned();
                if cut && s.ends_with('\u{FFFD}') {
                    // a character split at the cap
                    s.pop();
                }
                Self::Text(s, cut)
            }
            ValueRef::Blob(b) => Self::Blob(b.len()),
        }
    }
}

/// Rows from `offset` and the column names; `raw` when the statement could not be wrapped
/// (no filter, sort or count; at most [`RAW_CAP`] rows).
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub columns: Vec<String>,
    pub offset: u64,
    pub rows: Vec<Vec<Cell>>,
    pub raw: bool,
}

/// A table or view.
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub view: bool,
    pub name: String,
}

/// A full value: text or number as text, blob bytes; `cut` past [`FULL_CAP`].
#[derive(Clone, Debug, PartialEq)]
pub enum Full {
    Null,
    Text(String, bool),
    Blob(Vec<u8>, bool),
}

impl Full {
    fn from_value(v: Value) -> Self {
        match v {
            Value::Null => Self::Null,
            Value::Integer(i) => Self::Text(i.to_string(), false),
            Value::Real(f) => Self::Text(f.to_string(), false),
            Value::Text(mut s) => {
                let cut = s.chars().count() > FULL_CAP;
                if cut {
                    let end = s.char_indices().nth(FULL_CAP).map_or(s.len(), |(i, _)| i);
                    s.truncate(end);
                }
                Self::Text(s, cut)
            }
            Value::Blob(mut b) => {
                let cut = b.len() > FULL_CAP;
                b.truncate(FULL_CAP);
                Self::Blob(b, cut)
            }
        }
    }

    /// One line for copy and CSV: blobs as hex, NULL empty.
    pub fn flat(&self) -> String {
        match self {
            Self::Null => String::new(),
            Self::Text(s, _) => s.clone(),
            Self::Blob(b, _) => b.iter().fold(String::new(), |mut s, x| {
                let _ = write!(s, "{x:02X}");
                s
            }),
        }
    }
}

/// Offset, 16 hex bytes and their ASCII per line.
pub fn hex_dump(b: &[u8]) -> String {
    let mut s = String::new();
    for (i, row) in b.chunks(16).enumerate() {
        let _ = write!(s, "{:08X} ", i * 16);
        for x in row {
            let _ = write!(s, " {x:02X}");
        }
        s.push_str(&"   ".repeat(16 - row.len()));
        s.push_str("  ");
        s.extend(row.iter().map(|&x| {
            if x.is_ascii_graphic() || x == b' ' {
                char::from(x)
            } else {
                '.'
            }
        }));
        s.push('\n');
    }
    s
}

/// A database opened read-only.
pub struct Db {
    conn: Connection,
    /// Opened `immutable` because it was locked: changes by others are not seen.
    pub snapshot: bool,
}

impl Db {
    /// Read-only; a locked or WAL file the reader cannot join opens as an immutable snapshot.
    pub fn open(path: &Path) -> Result<Self> {
        match Self::open_with(path, false) {
            Err(Error::Sql(e))
                if matches!(
                    e.sqlite_error_code(),
                    Some(
                        ErrorCode::DatabaseBusy
                            | ErrorCode::DatabaseLocked
                            | ErrorCode::CannotOpen
                            | ErrorCode::ReadOnly
                    )
                ) =>
            {
                Self::open_with(path, true)
            }
            r => r,
        }
    }

    fn open_with(path: &Path, immutable: bool) -> Result<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(uri(path, immutable), flags)?;
        // temp tables would still be writable on a read-only connection
        conn.pragma_update(None, "query_only", true)?;
        // reads the header: not a database, locked, ... fail here, not on the first screen
        conn.query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
            r.get::<_, i64>(0)
        })?;
        Ok(Self {
            conn,
            snapshot: immutable,
        })
    }

    /// Tables, then views, by name.
    pub fn objects(&self) -> Result<Vec<Object>> {
        let mut st = self.conn.prepare(
            "SELECT type = 'view', name FROM sqlite_schema \
             WHERE type IN ('table', 'view') ORDER BY 1, name",
        )?;
        let rows = st.query_map([], |r| {
            Ok(Object {
                view: r.get(0)?,
                name: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// CREATE statements of the object and of its indexes and triggers.
    pub fn schema(&self, name: &str) -> Result<String> {
        let mut st = self.conn.prepare(
            "SELECT sql FROM sqlite_schema WHERE (name = ?1 OR tbl_name = ?1) \
             AND sql IS NOT NULL ORDER BY name <> ?1, type, name",
        )?;
        let parts = st
            .query_map([name], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(parts.join(";\n\n") + ";")
    }

    /// Column names and whether the statement must run raw (cannot be a subquery).
    fn shape(&self, q: &Query) -> Result<(Vec<String>, bool)> {
        let base = q.base();
        let names =
            |st: &rusqlite::Statement| st.column_names().map(str::to_owned).collect::<Vec<_>>();
        // the raw statement's own error says more than the wrapped one's; its names are the
        // user's (a subquery renames duplicates to `id:1`)
        let cols = names(&self.conn.prepare(&base)?);
        let raw = self
            .conn
            .prepare(&format!("SELECT * FROM ({base})"))
            .is_err();
        Ok((cols, raw))
    }

    /// `SELECT what` over the query with filter and sort; columns renamed `c0..` so duplicate
    /// names (joins) cannot clash.
    fn wrapped(q: &Query, n: usize, what: &str, order: bool) -> String {
        let cols: Vec<String> = (0..n).map(|i| format!("c{i}")).collect();
        let mut sql = format!(
            "WITH __tc_rows({}) AS ({}) SELECT {what} FROM __tc_rows",
            cols.join(","),
            q.base()
        );
        if !q.filter.is_empty() {
            let like: Vec<String> = cols
                .iter()
                .map(|c| format!("{c} LIKE ?1 ESCAPE '\\'"))
                .collect();
            let _ = write!(sql, " WHERE {}", like.join(" OR "));
        }
        if order && let Some((c, desc)) = q.sort.filter(|s| s.0 < n) {
            let _ = write!(sql, " ORDER BY c{c}{}", if desc { " DESC" } else { "" });
        }
        sql
    }

    /// Rows of the (filtered) query; raw statements count up to [`RAW_CAP`].
    pub fn count(&self, q: &Query) -> Result<u64> {
        let (cols, raw) = self.shape(q)?;
        if raw {
            let mut st = self.conn.prepare(&q.base())?;
            let mut rows = st.query([])?;
            let mut n = 0;
            while n < RAW_CAP as u64 && rows.next()?.is_some() {
                n += 1;
            }
            return Ok(n);
        }
        let sql = Self::wrapped(q, cols.len(), "count(*)", false);
        let n: i64 = self
            .conn
            .query_row(&sql, params_from_iter(q.pattern()), |r| r.get(0))?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// Rows `offset..offset + len`.
    pub fn page(&self, q: &Query, offset: u64, len: usize) -> Result<Page> {
        let (columns, raw) = self.shape(q)?;
        let n = columns.len();
        let mut page = Page {
            columns,
            offset,
            rows: Vec::new(),
            raw,
        };
        let to_cells = |r: &rusqlite::Row| -> rusqlite::Result<Vec<Cell>> {
            (0..n).map(|i| r.get_ref(i).map(Cell::from_ref)).collect()
        };
        if raw {
            let mut st = self.conn.prepare(&q.base())?;
            let mut rows = st.query([])?;
            let (skip, end) = (offset as usize, (offset as usize + len).min(RAW_CAP));
            let mut i = 0;
            while i < end
                && let Some(r) = rows.next()?
            {
                if i >= skip {
                    page.rows.push(to_cells(r)?);
                }
                i += 1;
            }
            return Ok(page);
        }
        let sql = format!(
            "{} LIMIT {len} OFFSET {offset}",
            Self::wrapped(q, n, "*", true)
        );
        let mut st = self.conn.prepare(&sql)?;
        let mut rows = st.query(params_from_iter(q.pattern()))?;
        while let Some(r) = rows.next()? {
            page.rows.push(to_cells(r)?);
        }
        Ok(page)
    }

    /// Every value of row `row`, each capped at [`FULL_CAP`].
    pub fn row(&self, q: &Query, row: u64) -> Result<Vec<Full>> {
        let (cols, raw) = self.shape(q)?;
        let n = cols.len();
        let read = |r: &rusqlite::Row| -> rusqlite::Result<Vec<Full>> {
            (0..n)
                .map(|i| r.get::<_, Value>(i).map(Full::from_value))
                .collect()
        };
        let missing = || Error::Msg(format!("row {} is gone", row + 1));
        if raw {
            let mut st = self.conn.prepare(&q.base())?;
            let mut rows = st.query([])?;
            for _ in 0..row {
                rows.next()?.ok_or_else(missing)?;
            }
            return Ok(read(rows.next()?.ok_or_else(missing)?)?);
        }
        // one byte / char past the cap tells `Full` the value was cut
        let cap = FULL_CAP + 1;
        let what: Vec<String> = (0..n)
            .map(|i| {
                format!("CASE WHEN typeof(c{i}) IN ('text','blob') THEN substr(c{i},1,{cap}) ELSE c{i} END")
            })
            .collect();
        let sql = format!(
            "{} LIMIT 1 OFFSET {row}",
            Self::wrapped(q, n, &what.join(","), true)
        );
        let mut st = self.conn.prepare(&sql)?;
        let mut rows = st.query(params_from_iter(q.pattern()))?;
        Ok(read(rows.next()?.ok_or_else(missing)?)?)
    }

    /// Writes all rows (filter and sort applied) as CSV to `target` via a `.tc-tmp-*` file next
    /// to it, publishing it only when complete: over an existing `target` only with `overwrite`
    /// (keeping its permissions). Refuses to write over the database itself.
    pub fn export_csv(
        &self,
        q: &Query,
        target: &Path,
        overwrite: bool,
        progress: &AtomicU64,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let own = self.conn.path().map(PathBuf::from);
        if let (Some(own), Ok(t)) = (own, fs::canonicalize(target))
            && fs::canonicalize(own).is_ok_and(|o| o == t)
        {
            return Err(Error::Msg("cannot write over the open database".into()));
        }
        let dir = match target.parent() {
            Some(d) if !d.as_os_str().is_empty() => d,
            _ => Path::new("."),
        };
        let mut b = tempfile::Builder::new();
        b.prefix(".tc-tmp-");
        // a new file gets the mode of a plain create (umask), not the temp file's 0600
        #[cfg(unix)]
        b.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
        let tmp = b.tempfile_in(dir)?;
        let mut out = BufWriter::new(tmp.as_file());
        self.write_csv(q, &mut out, progress, cancel)?;
        out.into_inner().map_err(io::IntoInnerError::into_error)?;
        let tmp = tmp.into_temp_path();
        if !overwrite {
            // a file created since the user was asked stays
            return Ok(tmp.persist_noclobber(target).map_err(|e| e.error)?);
        }
        if let Ok(m) = fs::metadata(target) {
            fs::set_permissions(&tmp, m.permissions())?;
        }
        tc_core::ops::rename_over(&tmp, target)?;
        // renamed away: nothing left to remove
        let _ = tmp.keep();
        Ok(())
    }

    fn write_csv(
        &self,
        q: &Query,
        out: &mut impl Write,
        progress: &AtomicU64,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let (cols, raw) = self.shape(q)?;
        let n = cols.len();
        csv_line(out, cols.iter().map(String::as_str))?;
        let sql = if raw {
            q.base()
        } else {
            Self::wrapped(q, n, "*", true)
        };
        let mut st = self.conn.prepare(&sql)?;
        let params: Vec<Value> = if raw {
            Vec::new()
        } else {
            q.pattern().into_iter().collect()
        };
        let mut rows = st.query(params_from_iter(params))?;
        while let Some(r) = rows.next()? {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let vals = (0..n)
                .map(|i| r.get::<_, Value>(i).map(full_flat))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            csv_line(out, vals.iter().map(String::as_str))?;
            progress.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }
}

/// A value for CSV, never cut.
fn full_flat(v: Value) -> String {
    match v {
        Value::Text(s) => s,
        v => Full::from_value(v).flat(),
    }
}

/// One CSV record: fields with `,`, `"` or a line break quoted, quotes doubled.
fn csv_line<'a>(out: &mut impl Write, fields: impl Iterator<Item = &'a str>) -> io::Result<()> {
    let mut line = String::new();
    for (i, f) in fields.enumerate() {
        if i > 0 {
            line.push(',');
        }
        if f.contains([',', '"', '\n', '\r']) {
            line.push('"');
            line.push_str(&f.replace('"', "\"\""));
            line.push('"');
        } else {
            line.push_str(f);
        }
    }
    line.push_str("\r\n");
    out.write_all(line.as_bytes())
}

type Job<R> = Box<dyn FnOnce(&Db) -> R + Send>;

/// Thread owning the connection: jobs run in order, results come back in order.
pub struct Worker<R> {
    tx: Sender<Job<R>>,
    rx: Receiver<R>,
    interrupt: InterruptHandle,
    pending: usize,
    pub snapshot: bool,
}

impl<R: Send + 'static> Worker<R> {
    pub fn spawn(db: Db) -> Self {
        let (tx, jobs) = channel::<Job<R>>();
        let (done, rx) = channel();
        let interrupt = db.conn.get_interrupt_handle();
        let snapshot = db.snapshot;
        thread::spawn(move || {
            while let Ok(job) = jobs.recv() {
                if done.send(job(&db)).is_err() {
                    break;
                }
            }
        });
        Self {
            tx,
            rx,
            interrupt,
            pending: 0,
            snapshot,
        }
    }

    pub fn send(&mut self, job: impl FnOnce(&Db) -> R + Send + 'static) {
        if self.tx.send(Box::new(job)).is_ok() {
            self.pending += 1;
        }
    }

    /// A finished job's result, if any.
    pub fn try_recv(&mut self) -> Option<R> {
        match self.rx.try_recv() {
            Ok(r) => {
                self.pending -= 1;
                Some(r)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.pending = 0;
                None
            }
        }
    }

    pub fn busy(&self) -> bool {
        self.pending > 0
    }

    /// Stops the running statement; it returns an `interrupted` error.
    pub fn interrupt(&self) {
        self.interrupt.interrupt();
    }
}

impl<R> Drop for Worker<R> {
    fn drop(&mut self) {
        // the thread ends after the running job, which this cuts short
        self.interrupt.interrupt();
    }
}

#[cfg(test)]
mod tests;
