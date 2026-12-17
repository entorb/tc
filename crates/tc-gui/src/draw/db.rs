//! SQLite browser screen: object list, rows grid (one page, the columns around the cursor
//! that fit), or a schema / value text. Keys and loading live in `app/tools/db.rs`.

use super::tools::panel_head;
use super::widgets::{cell, click_table, left, page_rows, right};
use super::{ACCENT, MUTED, mono};
use eframe::egui::{Color32, Label, RichText, TextStyle, Ui};
use egui_extras::Column;
use tc_gui::app::{App, DbView, Grid, Mode, TextView};
use tc_gui::fmt;
use tc_gui::{KeyCode, KeyEvent, KeyModifiers};

/// Widest grid column, in characters.
const MAX_CHARS: usize = 40;

pub(super) fn draw_db(ui: &mut Ui, app: &mut App) {
    let Mode::Db(v) = &mut app.mode else {
        return;
    };
    panel_head(ui, &fmt::db_heading(v), Some(fmt::db_note(v)));
    let (row_h, h) = page_rows(ui);
    app.page = h;
    // only the cursor row is highlighted, not the row under the pointer (as in the panels)
    ui.visuals_mut().widgets.hovered.bg_fill = Color32::TRANSPARENT;
    let key = if let Some(t) = &v.text {
        text_screen(ui, t, h);
        None
    } else if let Some(g) = &mut v.grid {
        grid_table(ui, g, row_h, h)
    } else {
        objects_table(ui, v, row_h, h)
    };
    if let Some(code) = key {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }
}

fn text_screen(ui: &mut Ui, t: &TextView, h: usize) {
    ui.label(RichText::new(&t.title).strong());
    for l in t.lines.iter().skip(t.top).take(h.saturating_sub(1)) {
        ui.add(Label::new(RichText::new(l).font(mono())).truncate());
    }
}

/// Tables and views; a click selects, a double click opens.
fn objects_table(ui: &mut Ui, v: &mut DbView, row_h: f32, h: usize) -> Option<KeyCode> {
    let shown = v.shown();
    let pos = shown.iter().position(|&i| i == v.sel).unwrap_or(0);
    let start = pos / h * h;
    let rows: Vec<[String; 3]> = shown
        .iter()
        .skip(start)
        .take(h)
        .map(|&i| fmt::db_object_row(v, i))
        .collect();
    let cols = [
        Column::exact(60.0),
        Column::remainder().clip(true),
        Column::exact(120.0),
    ];
    let (clicked, _) = click_table(
        ui,
        &cols,
        &["Type", "Name", "Rows"],
        &[2],
        (row_h, start, rows.len(), pos),
        |row, i| {
            let [kind, name, count] = &rows[i - start];
            row.col(|ui| left(ui, kind.as_str()));
            row.col(|ui| left(ui, name.as_str()));
            row.col(|ui| right(ui, count.as_str()));
        },
    );
    let (k, double) = clicked?;
    v.sel = shown.get(k).copied().unwrap_or(v.sel);
    double.then_some(KeyCode::Enter)
}

/// The cursor page of rows, columns from the first one that still lets the cursor column fit.
fn grid_table(ui: &mut Ui, g: &mut Grid, row_h: f32, h: usize) -> Option<KeyCode> {
    let start = g.row / h as u64 * h as u64;
    let rows = if g.page.offset == start {
        &g.page.rows[..g.page.rows.len().min(h)]
    } else {
        &[]
    };
    let texts: Vec<Vec<(String, bool, bool)>> = rows
        .iter()
        .map(|r| r.iter().map(fmt::db_cell).collect())
        .collect();
    let char_w = ui.text_style_height(&TextStyle::Body) * 0.6;
    let widths: Vec<f32> = (g.page.columns.iter().enumerate())
        .map(|(c, name)| {
            let chars = (texts.iter().filter_map(|r| r.get(c)))
                .map(|t| t.0.chars().count())
                .chain([name.chars().count() + 2])
                .max()
                .unwrap_or(4)
                .clamp(4, MAX_CHARS);
            chars as f32 * char_w + 16.0
        })
        .collect();
    let (first, last) = visible_cols(&widths, g.col, ui.available_width());
    let titles: Vec<String> = (first..last)
        .map(|c| {
            let arrow = match g.query.sort {
                Some((s, false)) if s == c => " ⏶",
                Some((s, true)) if s == c => " ⏷",
                _ => "",
            };
            format!("{}{arrow}", g.page.columns[c])
        })
        .collect();
    let mut cols: Vec<Column> = (first..last)
        .map(|c| Column::exact(widths[c]).clip(true))
        .collect();
    if let Some(l) = cols.last_mut() {
        *l = Column::remainder().clip(true);
    }
    let right_cols: Vec<usize> = (first..last)
        .filter(|&c| texts.first().and_then(|r| r.get(c)).is_some_and(|t| t.1))
        .map(|c| c - first)
        .collect();
    let sel = usize::try_from(g.row - start).unwrap_or(0);
    let cur = g.col;
    let (clicked, head) = click_table(
        ui,
        &cols,
        &titles,
        &right_cols,
        (row_h, 0, texts.len(), sel),
        |row, i| {
            for (k, (t, right, dim)) in texts[i][first..last].iter().enumerate() {
                let c = first + k;
                let mut rt = RichText::new(t.as_str());
                if *dim {
                    rt = rt.color(MUTED);
                }
                if i == sel && c == cur {
                    rt = rt.color(ACCENT).strong();
                }
                row.col(|ui| {
                    cell(ui, *right, |ui| ui.add(Label::new(rt).truncate()));
                });
            }
        },
    );
    if let Some(k) = head {
        g.col = first + k;
        return Some(KeyCode::F(6));
    }
    let (i, double) = clicked?;
    g.row = start + i as u64;
    double.then_some(KeyCode::Enter)
}

/// Columns `first..last` that fit `avail`, the cursor column always among them.
fn visible_cols(widths: &[f32], cur: usize, avail: f32) -> (usize, usize) {
    if widths.is_empty() {
        return (0, 0);
    }
    let cur = cur.min(widths.len() - 1);
    let (mut first, mut used) = (cur, widths[cur]);
    while first > 0 && used + widths[first - 1] <= avail {
        first -= 1;
        used += widths[first];
    }
    let mut last = cur + 1;
    while last < widths.len() && used + widths[last] <= avail {
        used += widths[last];
        last += 1;
    }
    (first, last)
}

#[cfg(test)]
mod tests {
    use super::visible_cols;

    #[test]
    fn cursor_column_stays_visible() {
        let w = [100.0; 10];
        assert_eq!(visible_cols(&w, 0, 350.0), (0, 3));
        assert_eq!(visible_cols(&w, 9, 350.0), (7, 10));
        assert_eq!(visible_cols(&w, 5, 1e6), (0, 10));
        assert_eq!(visible_cols(&w, 4, 50.0), (4, 5));
        assert_eq!(visible_cols(&[], 0, 50.0), (0, 0));
    }
}
