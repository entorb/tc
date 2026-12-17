//! SQLite browser texts: cells, object rows, title note and status line.

use super::thousands;
use crate::app::DbView;
use std::sync::atomic::Ordering;
use tc_core::edit::human;
use tc_db::Cell;

/// Grid text of a value; true for numbers (right-aligned) and NULL (dimmed) as (right, dim).
pub fn db_cell(c: &Cell) -> (String, bool, bool) {
    match c {
        Cell::Null => ("NULL".into(), false, true),
        Cell::Int(i) => (i.to_string(), true, false),
        Cell::Real(f) => (f.to_string(), true, false),
        Cell::Text(s, cut) => {
            let mut t: String = s
                .chars()
                .take(200)
                .map(|c| match c {
                    '\n' => '¶',
                    '\t' | '\r' => ' ',
                    c => c,
                })
                .collect();
            if *cut || s.chars().nth(200).is_some() {
                t.push('…');
            }
            (t, false, false)
        }
        Cell::Blob(n) => (format!("<blob {}>", human(*n as u64)), false, true),
    }
}

/// Object list row: type, name, rows (counted in the background, `?` when it failed).
pub fn db_object_row(v: &DbView, i: usize) -> [String; 3] {
    let o = &v.objects[i];
    let rows = match v.counts.get(i) {
        Some(Some(Some(n))) => thousands(*n),
        Some(Some(None)) => "?".into(),
        _ => String::new(),
    };
    let kind = if o.view { "view" } else { "table" };
    [kind.into(), o.name.clone(), rows]
}

/// Right side of the header: read-only, snapshot, what the grid shows.
pub fn db_note(v: &DbView) -> String {
    let mut s = String::from("read-only");
    if v.snapshot {
        s.push_str(", locked: snapshot, may be stale");
    }
    s
}

/// Heading: the file, then the table or query shown.
pub fn db_heading(v: &DbView) -> String {
    let name = v.title.rsplit(['/', '\\']).next().unwrap_or(&v.title);
    match &v.grid {
        None => format!("{name}{}", v.filter.tag()),
        Some(g) => {
            let what = match &g.query.source {
                tc_db::Source::Table(t) => t.clone(),
                tc_db::Source::Sql(_) => "query".into(),
            };
            format!("{name} › {what}{}", g.filter.tag())
        }
    }
}

/// Status line: question, progress, error, else the position.
pub fn db_status(v: &DbView) -> String {
    if let Some(t) = &v.overwrite {
        return format!(
            "{} exists: overwrite?   [y] Overwrite   [Esc] Keep",
            t.display()
        );
    }
    if let Some(ex) = &v.export {
        let n = ex.rows.load(Ordering::Relaxed);
        return format!(
            "exporting to {}: {} rows   [Esc] Cancel",
            ex.target.display(),
            thousands(n)
        );
    }
    if let Some(e) = &v.error {
        return e.clone();
    }
    if v.busy() {
        return "running…   [Esc] Stop".into();
    }
    if let Some(t) = &v.text {
        return format!("{} lines   Esc back", t.lines.len());
    }
    match &v.grid {
        Some(g) if g.total == Some(0) => "0 rows".into(),
        Some(g) => {
            let total = g.total.map_or_else(|| "?".into(), thousands);
            let sort = match g.query.sort {
                Some((c, desc)) => format!(
                    "   sorted by {}{}",
                    g.page.columns.get(c).map_or("?", String::as_str),
                    if desc { " desc" } else { "" }
                ),
                None => String::new(),
            };
            let raw = if g.page.raw {
                format!(
                    "   (statement shown as is, first {} rows)",
                    thousands(tc_db::RAW_CAP as u64)
                )
            } else {
                String::new()
            };
            format!("row {} of {total}{sort}{raw}", thousands(g.row + 1))
        }
        None => format!("{} tables and views", v.objects.len()),
    }
}
