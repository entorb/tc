//! SQLite browser (F3 on a `.db` / `.sqlite` / `.sqlite3` file): tables and views, their rows
//! page by page, schema, the user's own SQL, filter, sort, copy and CSV export. Read-only;
//! every query runs on the database's worker thread.

use crate::app::widgets::{list_step, trim_file_name};
use crate::app::{App, Ask, Filter, Mode};
use crate::{KeyCode, KeyEvent, KeyModifiers};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tc_core::view::Viewer;
use tc_db::{Cell, Db, Full, Object, Page, Query, Source, Worker};

/// Text popup lines are cut here (cell values with long lines).
const WRAP: usize = 100;

/// What an answer has to say besides updating the view.
enum Note {
    Error(String),
    Copy(String),
}

/// The value of an answer, or return its error as the note.
macro_rules! ok {
    ($r:expr) => {
        match $r {
            Ok(x) => x,
            Err(e) => return Some(Note::Error(e.to_string())),
        }
    };
}

/// A worker's answer, with the grid generation it was asked for (older ones are dropped).
pub(in crate::app) enum Done {
    Objects(tc_db::Result<Vec<Object>>),
    Count(usize, tc_db::Result<u64>),
    Total(u64, tc_db::Result<u64>),
    /// Rows of the window (offset, rows).
    Page(u64, (u64, usize), tc_db::Result<Page>),
    /// Full values of the row (row, column) asked about and what to do with them.
    Row(u64, (u64, usize), Use, tc_db::Result<Vec<Full>>),
    /// Schema text, asked for from the grid generation (None: the object list).
    Schema(Option<u64>, String, tc_db::Result<String>),
    Export(PathBuf, tc_db::Result<()>),
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::app) enum Use {
    Detail,
    CopyCell,
    CopyRow,
}

/// Rows of one table, view or query.
pub struct Grid {
    pub query: Query,
    pub filter: Filter,
    /// Loaded rows (one page) and column names.
    pub page: Page,
    /// Rows matching, once counted.
    pub total: Option<u64>,
    pub row: u64,
    pub col: usize,
    /// Bumped by each new query (filter, sort, refresh): answers to older ones are dropped.
    serial: u64,
    /// Page (offset, rows) asked for and not yet back.
    asked: Option<(u64, usize)>,
    /// Page (offset, rows) shown in `page`.
    loaded: Option<(u64, usize)>,
    /// The query failed: no more pages are asked for until it changes.
    failed: bool,
}

impl Grid {
    fn new(query: Query, serial: u64) -> Self {
        Self {
            query,
            filter: Filter::default(),
            page: Page::default(),
            total: None,
            row: 0,
            col: 0,
            serial,
            asked: None,
            loaded: None,
            failed: false,
        }
    }

    /// Last row the cursor may reach: the count, else the end of the loaded page.
    fn len(&self) -> u64 {
        self.total
            .unwrap_or(self.page.offset + self.page.rows.len() as u64)
    }

    /// The cell under the cursor, when its page is loaded.
    pub fn cell(&self, row: u64, col: usize) -> Option<&Cell> {
        let i = usize::try_from(row.checked_sub(self.page.offset)?).ok()?;
        self.page.rows.get(i)?.get(col)
    }
}

/// Text shown over the screen: schema or one value.
pub struct TextView {
    pub title: String,
    /// The text as is (copy), `lines` cut for display.
    text: String,
    pub lines: Vec<String>,
    pub top: usize,
}

/// Running export: target, rows written, cancel.
pub struct Export {
    pub target: PathBuf,
    pub rows: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
}

pub struct DbView {
    pub title: String,
    pub snapshot: bool,
    work: Worker<Done>,
    pub objects: Vec<Object>,
    /// Row count per object: `None` not counted yet, `Some(None)` failed or interrupted.
    pub counts: Vec<Option<Option<u64>>>,
    /// Object list `/` filter and cursor (index into `objects`).
    pub filter: Filter,
    pub sel: usize,
    pub grid: Option<Grid>,
    pub text: Option<TextView>,
    /// Last SQL typed (F2 offers it again).
    sql: String,
    pub error: Option<String>,
    pub export: Option<Export>,
    /// Export target that exists: overwrite asked.
    pub overwrite: Option<PathBuf>,
    /// What F5 exports, until the prompt is answered.
    export_query: Option<Query>,
    /// Requests the user waits for (not counts).
    waiting: usize,
    /// Object being counted in the background.
    counting: Option<usize>,
    serial: u64,
}

impl DbView {
    fn new(title: String, db: Db) -> Self {
        let mut work = Worker::spawn(db);
        work.send(|db| Done::Objects(db.objects()));
        Self {
            title,
            snapshot: work.snapshot,
            work,
            objects: Vec::new(),
            counts: Vec::new(),
            filter: Filter::default(),
            sel: 0,
            grid: None,
            text: None,
            sql: String::new(),
            error: None,
            export: None,
            overwrite: None,
            export_query: None,
            waiting: 1,
            counting: None,
            serial: 0,
        }
    }

    /// Objects matching the `/` filter, as indices.
    pub fn shown(&self) -> Vec<usize> {
        (0..self.objects.len())
            .filter(|&i| self.filter.matches(&self.objects[i].name))
            .collect()
    }

    /// A query the user waits for or an export runs.
    pub fn busy(&self) -> bool {
        self.waiting > 0 || self.export.is_some()
    }

    /// Any job runs, background counts included (ticks come fast).
    pub fn working(&self) -> bool {
        self.work.busy()
    }

    /// A job the user waits for; a background count goes first, so it is stopped.
    fn ask(&mut self, job: impl FnOnce(&Db) -> Done + Send + 'static) {
        if self.counting.is_some() {
            self.work.interrupt();
        }
        self.waiting += 1;
        self.work.send(job);
    }

    /// New query for the grid: count and first page come back.
    fn grid_open(&mut self, query: Query) {
        self.serial += 1;
        let mut g = Grid::new(query, self.serial);
        // filter, sort or refresh of the same rows: the query carries them, keep the column
        if let Some(old) = self.grid.take()
            && old.query.source == g.query.source
        {
            g.filter = old.filter;
            g.col = old.col;
        }
        let (q, serial) = (g.query.clone(), g.serial);
        self.grid = Some(g);
        self.ask(move |db| Done::Total(serial, db.count(&q)));
    }

    /// Asks for the page holding the cursor when it is not loaded or asked for.
    fn want_page(&mut self, page: usize) {
        let Some(g) = &mut self.grid else { return };
        let want = (g.row / page as u64 * page as u64, page);
        if g.failed || g.loaded == Some(want) || g.asked == Some(want) {
            return;
        }
        g.asked = Some(want);
        let (q, serial) = (g.query.clone(), g.serial);
        self.ask(move |db| Done::Page(serial, want, db.page(&q, want.0, want.1)));
    }

    /// Next uncounted table, when nothing else runs.
    fn count_next(&mut self) {
        if self.work.busy() || self.grid.is_some() {
            return;
        }
        let Some(i) = self.counts.iter().position(Option::is_none) else {
            return;
        };
        self.counting = Some(i);
        let q = Query::table(&self.objects[i].name);
        self.work.send(move |db| Done::Count(i, db.count(&q)));
    }

    fn done(&mut self, d: Done) -> Option<Note> {
        if !matches!(d, Done::Count(..) | Done::Export(..)) {
            self.waiting = self.waiting.saturating_sub(1);
        }
        let serial = self.grid.as_ref().map(|g| g.serial);
        match d {
            Done::Objects(r) => {
                self.objects = ok!(r);
                self.counts = vec![None; self.objects.len()];
                self.sel = self.sel.min(self.objects.len().saturating_sub(1));
            }
            Done::Count(i, r) => {
                self.counting = None;
                if let Some(c) = self.counts.get_mut(i) {
                    *c = Some(r.ok());
                }
            }
            Done::Total(g, r) if Some(g) == serial => {
                let grid = self.grid.as_mut()?;
                grid.failed |= r.is_err();
                grid.total = Some(ok!(r));
                grid.row = grid.row.min(grid.total?.saturating_sub(1));
            }
            Done::Page(g, w, r) if Some(g) == serial => {
                let grid = self.grid.as_mut()?;
                if grid.asked == Some(w) {
                    grid.asked = None;
                }
                grid.loaded = Some(w);
                grid.failed |= r.is_err();
                grid.page = ok!(r);
                grid.col = grid.col.min(grid.page.columns.len().saturating_sub(1));
            }
            Done::Row(g, at, u, r) if Some(g) == serial => return self.row_done(at, u, r),
            Done::Schema(g, title, r) if g == serial => {
                let text = ok!(r);
                self.text = Some(text_view(title, &text));
            }
            Done::Export(target, r) => {
                self.export = None;
                return Some(Note::Error(match r {
                    Ok(()) => format!("exported to {}", target.display()),
                    Err(e) => format!("{}: {e}", target.display()),
                }));
            }
            // an older grid's answer
            _ => {}
        }
        None
    }

    fn row_done(
        &mut self,
        (at, col): (u64, usize),
        u: Use,
        r: tc_db::Result<Vec<Full>>,
    ) -> Option<Note> {
        let row = ok!(r);
        let g = self.grid.as_ref()?;
        let col = col.min(row.len().saturating_sub(1));
        match u {
            Use::CopyRow => {
                let line: Vec<String> = row
                    .iter()
                    .map(|v| v.flat().replace(['\t', '\n'], " "))
                    .collect();
                return Some(Note::Copy(line.join("\t")));
            }
            Use::CopyCell => return Some(Note::Copy(row.get(col)?.flat())),
            Use::Detail => {}
        }
        let name = g.page.columns.get(col).cloned().unwrap_or_default();
        let (body, cut) = match row.get(col)? {
            Full::Null => ("NULL".to_owned(), false),
            Full::Text(s, cut) => (s.clone(), *cut),
            Full::Blob(b, cut) => (tc_db::hex_dump(b), *cut),
        };
        let more = if cut { " (first 1 MiB)" } else { "" };
        self.text = Some(text_view(format!("Row {}, {name}{more}", at + 1), &body));
        None
    }
}

/// Lines of `text`, long ones cut into pieces of [`WRAP`] chars.
fn text_view(title: String, text: &str) -> TextView {
    let mut lines = Vec::new();
    for l in text.lines() {
        let chars: Vec<char> = l.chars().collect();
        if chars.is_empty() {
            lines.push(String::new());
        }
        lines.extend(chars.chunks(WRAP).map(|c| c.iter().collect::<String>()));
    }
    TextView {
        title,
        text: text.to_owned(),
        lines,
        top: 0,
    }
}

/// Copy: Ctrl+C or Ctrl+Insert.
fn is_copy(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char('c') | KeyCode::Insert)
}

/// The viewer, or the browser for a SQLite file; on failure the popup saying why.
pub(in crate::app) fn view_mode(path: &Path, title: String) -> Mode {
    if tc_db::is_sqlite(path) {
        return match Db::open(path) {
            Ok(db) => Mode::Db(Box::new(DbView::new(title, db))),
            // a damaged or encrypted file, not a bug: no report
            Err(e) => Mode::Message(format!("{title}: {e}")),
        };
    }
    match Viewer::open(path) {
        Ok(view) => Mode::View { title, view },
        Err(e) => Mode::error(format!("{title}: {e}")),
    }
}

impl App {
    /// Worker answers; keeps the page under the cursor loaded and counts tables when idle.
    pub(in crate::app) fn db_tick(&mut self) {
        let Mode::Db(v) = &mut self.mode else { return };
        let mut copy = None;
        while let Some(d) = v.work.try_recv() {
            match v.done(d) {
                Some(Note::Copy(t)) => copy = Some(t),
                Some(Note::Error(e)) => v.error = Some(e),
                None => {}
            }
        }
        if copy.is_some() {
            self.copied = copy;
            v.error = Some("copied".into());
        }
        v.want_page(self.page.max(1));
        v.count_next();
    }

    pub(in crate::app) fn db_key(&mut self, key: KeyEvent, mut v: Box<DbView>) {
        v.error = None;
        let open = if v.overwrite.is_some() {
            self.db_overwrite_key(&mut v, key.code);
            true
        } else if let Some(ex) = &v.export {
            if key.code == KeyCode::Esc {
                ex.cancel.store(true, Ordering::Relaxed);
                // a slow query before the first row has no row loop to see the flag
                v.work.interrupt();
            }
            true
        } else if v.waiting > 0 && key.code == KeyCode::Esc {
            v.work.interrupt();
            true
        } else if let Some(t) = &mut v.text {
            // the title takes a line of the screen
            text_key(t, key, self.page.saturating_sub(1), &mut self.copied);
            if matches!(
                key.code,
                KeyCode::Esc | KeyCode::Enter | KeyCode::F(3) | KeyCode::Char('q')
            ) {
                v.text = None;
            }
            key.code != KeyCode::F(10)
        } else if v.grid.is_some() {
            self.grid_key(&mut v, key)
        } else {
            self.objects_key(&mut v, key)
        };
        if open {
            self.mode = Mode::Db(v);
            self.db_tick();
        }
    }

    /// Object list keys; false closes the browser.
    fn objects_key(&mut self, v: &mut DbView, key: KeyEvent) -> bool {
        if v.filter.key(key) {
            v.sel = v.shown().first().copied().unwrap_or(0);
            return true;
        }
        let shown = v.shown();
        let pos = shown.iter().position(|&i| i == v.sel).unwrap_or(0);
        let name = shown.get(pos).map(|&i| v.objects[i].name.clone());
        match key.code {
            KeyCode::Esc | KeyCode::F(10) | KeyCode::Char('q') => return false,
            KeyCode::Enter => {
                if let Some(n) = name {
                    v.grid_open(Query::table(&n));
                }
            }
            KeyCode::F(3) => {
                if let Some(n) = name {
                    v.ask(move |db| Done::Schema(None, format!("Schema: {n}"), db.schema(&n)));
                }
            }
            KeyCode::F(2) => self.db_ask(v, Ask::DbSql),
            KeyCode::F(5) => {
                if let Some(n) = name {
                    self.export_ask(v, &n, Query::table(&n));
                }
            }
            KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                v.ask(|db| Done::Objects(db.objects()));
            }
            code => {
                if let Some(p) = list_step(code, pos, shown.len(), self.page) {
                    v.sel = shown.get(p).copied().unwrap_or(0);
                }
            }
        }
        true
    }

    /// Rows keys; false closes the browser.
    fn grid_key(&mut self, v: &mut DbView, key: KeyEvent) -> bool {
        let Some(g) = &mut v.grid else { return true };
        let raw = g.page.raw;
        if g.filter.key(key) {
            if raw {
                g.filter = Filter::default();
                v.error = Some("filter and sort: SELECT statements only".into());
            } else if g.filter.line.text != g.query.filter {
                let mut q = g.query.clone();
                q.filter.clone_from(&g.filter.line.text);
                v.grid_open(q);
            }
            return true;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let (at, serial) = ((g.row, g.col), g.serial);
        let q = g.query.clone();
        match key.code {
            KeyCode::F(10) | KeyCode::Char('q') => return false,
            KeyCode::Esc => v.grid = None,
            KeyCode::Left => g.col = g.col.saturating_sub(1),
            KeyCode::Right => g.col = (g.col + 1).min(g.page.columns.len().saturating_sub(1)),
            KeyCode::Enter => v.ask(move |db| Done::Row(serial, at, Use::Detail, db.row(&q, at.0))),
            KeyCode::Char('C') if ctrl => {
                v.ask(move |db| Done::Row(serial, at, Use::CopyRow, db.row(&q, at.0)));
            }
            _ if is_copy(key) => {
                v.ask(move |db| Done::Row(serial, at, Use::CopyCell, db.row(&q, at.0)));
            }
            KeyCode::F(6) if raw => {
                v.error = Some("filter and sort: SELECT statements only".into())
            }
            KeyCode::F(6) => {
                let col = g.col;
                let mut q = q;
                q.sort = match q.sort {
                    Some((c, false)) if c == col => Some((col, true)),
                    Some((c, true)) if c == col => None,
                    _ => Some((col, false)),
                };
                v.grid_open(q);
            }
            KeyCode::Char('r') if ctrl => v.grid_open(q),
            KeyCode::F(3) => match q.source {
                Source::Table(n) => {
                    let g = Some(serial);
                    v.ask(move |db| Done::Schema(g, format!("Schema: {n}"), db.schema(&n)));
                }
                Source::Sql(s) => v.text = Some(text_view("Query".into(), &s)),
            },
            KeyCode::F(2) => self.db_ask(v, Ask::DbSql),
            KeyCode::F(5) => {
                let name = match &q.source {
                    Source::Table(n) => n.clone(),
                    Source::Sql(_) => "query".into(),
                };
                self.export_ask(v, &name, q);
            }
            code => {
                let len = usize::try_from(g.len()).unwrap_or(usize::MAX);
                let at = usize::try_from(g.row).unwrap_or(usize::MAX);
                if let Some(p) = list_step(code, at, len, self.page) {
                    g.row = p as u64;
                }
            }
        }
        true
    }

    fn db_overwrite_key(&mut self, v: &mut DbView, code: KeyCode) {
        let Some(target) = v.overwrite.take() else {
            return;
        };
        if matches!(code, KeyCode::Char('y' | 'Y') | KeyCode::Enter) {
            self.export_run(v, target, true);
        }
    }

    /// F2 / F5 prompt; its answer comes back through [`App::db_submit`].
    fn db_ask(&mut self, v: &DbView, ask: Ask) {
        self.ask(ask);
        if let (Some(i), Ask::DbSql) = (&mut self.input, ask) {
            i.text.replace(v.sql.clone(), v.sql.chars().count());
        }
    }

    /// Export prompt, prefilled with `<other panel>/<name>.csv` (local panels only).
    fn export_ask(&mut self, v: &mut DbView, name: &str, q: Query) {
        let other = &self.panels[1 - self.active];
        let dir = if other.remote().is_none() && other.archive().is_none() {
            other.path().to_owned()
        } else {
            Default::default()
        };
        let file: String = name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || "-_.".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let path = dir.join(format!("{file}.csv")).display().to_string();
        v.export_query = Some(q);
        self.db_ask(v, Ask::DbExport);
        if let Some(i) = &mut self.input {
            i.text.replace(path.clone(), path.chars().count());
        }
    }

    fn export_run(&mut self, v: &mut DbView, target: PathBuf, overwrite: bool) {
        let Some(q) = v.export_query.take() else {
            return;
        };
        let ex = Export {
            target: target.clone(),
            rows: Arc::default(),
            cancel: Arc::default(),
        };
        let (rows, cancel) = (ex.rows.clone(), ex.cancel.clone());
        v.export = Some(ex);
        v.work.send(move |db| {
            let r = db.export_csv(&q, &target, overwrite, &rows, &cancel);
            Done::Export(target, r)
        });
    }

    /// Answer of the F2 (SQL) or F5 (export path) prompt.
    pub(in crate::app) fn db_submit(&mut self, ask: Ask, text: &str) -> Result<(), String> {
        let Mode::Db(mut v) = std::mem::replace(&mut self.mode, Mode::Normal) else {
            return Ok(());
        };
        let res = match ask {
            Ask::DbSql if text.trim().is_empty() => Err("empty statement".into()),
            Ask::DbSql => {
                v.sql = text.to_owned();
                v.grid = None;
                v.grid_open(Query::sql(text));
                Ok(())
            }
            _ if text.trim().is_empty() => Err("empty path".into()),
            _ => {
                let target = PathBuf::from(trim_file_name(text));
                if target.exists() {
                    v.overwrite = Some(target);
                } else {
                    self.export_run(&mut v, target, false);
                }
                Ok(())
            }
        };
        self.mode = Mode::Db(v);
        res
    }
}

/// Keys of the schema / value text: scroll and copy.
fn text_key(t: &mut TextView, key: KeyEvent, page: usize, copied: &mut Option<String>) {
    if is_copy(key) {
        *copied = Some(t.text.clone());
        return;
    }
    let last = t.lines.len().saturating_sub(page.max(1));
    t.top = match key.code {
        KeyCode::Up => t.top.saturating_sub(1),
        KeyCode::Down => (t.top + 1).min(last),
        KeyCode::PageUp => t.top.saturating_sub(page),
        KeyCode::PageDown => (t.top + page).min(last),
        KeyCode::Home => 0,
        KeyCode::End => last,
        _ => t.top,
    };
}

#[cfg(test)]
mod tests;
