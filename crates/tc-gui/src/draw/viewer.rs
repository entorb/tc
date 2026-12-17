use super::{ACCENT, MARK, MUTED, SELECT_BG, TEXT, mono};
use crate::primary;
use eframe::egui::{
    self, Color32, Response, RichText, Sense, Stroke, TextFormat, TextStyle, Ui, Vec2,
    text::LayoutJob, vec2,
};
use tc_core::syntax::{Kind, Level, LineState, Syntax};
use tc_core::view::{Screen, TAB};
use tc_gui::app::{App, Mode};
use tc_gui::fmt::{self, Mark, editor_info};
use tc_gui::{KeyCode, KeyEvent, KeyModifiers};
/// Monospace cell size.
pub(super) fn cell(ui: &Ui) -> Vec2 {
    ui.painter().layout_no_wrap("M".into(), mono(), TEXT).size()
}

const KEYWORD: Color32 = Color32::from_rgb(198, 120, 221);
/// CSV column colors, cycling.
const COLUMNS: [Color32; 8] = [
    Color32::from_rgb(224, 108, 117),
    Color32::from_rgb(209, 154, 102),
    Color32::from_rgb(229, 192, 123),
    Color32::from_rgb(152, 195, 121),
    Color32::from_rgb(86, 182, 194),
    Color32::from_rgb(97, 175, 239),
    Color32::from_rgb(198, 120, 221),
    Color32::from_rgb(190, 190, 190),
];

fn level_color(l: Level) -> Color32 {
    match l {
        Level::Fatal => Color32::from_rgb(255, 85, 85),
        Level::Error => Color32::from_rgb(240, 100, 100),
        Level::Warn => Color32::from_rgb(229, 192, 123),
        Level::Info => Color32::from_rgb(152, 195, 121),
        Level::Debug => Color32::from_rgb(97, 175, 239),
        Level::Trace => MUTED,
    }
}

fn text_format(m: Mark) -> TextFormat {
    let mut f = TextFormat::simple(mono(), TEXT);
    match m.kind {
        Some(Kind::Keyword) => f.color = KEYWORD,
        Some(Kind::Str) => f.color = Color32::from_rgb(152, 195, 121),
        Some(Kind::Number) => f.color = Color32::from_rgb(209, 154, 102),
        Some(Kind::Comment) => {
            f.color = MUTED;
            f.italics = true;
        }
        Some(Kind::Bold) => f.color = Color32::WHITE,
        Some(Kind::Italic) => f.italics = true,
        Some(Kind::Column { idx, header }) => {
            f.color = COLUMNS[usize::from(idx) % COLUMNS.len()];
            if header {
                f.color = f.color.gamma_multiply(1.3);
                f.underline = Stroke::new(1.0, f.color);
            }
        }
        Some(Kind::Sep) => f.color = MUTED,
        Some(Kind::Time) => f.color = Color32::from_rgb(86, 156, 170),
        Some(Kind::Level(l)) => f.color = level_color(l),
        Some(Kind::Service) => f.color = KEYWORD,
        None => {}
    }
    if m.hit {
        f.color = Color32::BLACK;
        f.background = MARK;
    }
    if m.selected {
        f.background = SELECT_BG;
    }
    if m.bracket {
        f.underline = Stroke::new(1.0, ACCENT);
    }
    f
}

fn push_runs(job: &mut LayoutJob, runs: Vec<(String, Mark)>) {
    for (t, m) in runs {
        job.append(&t, 0.0, text_format(m));
    }
    job.append("\n", 0.0, TextFormat::simple(mono(), TEXT));
}

/// Text grid filling the rest of `ui` minus `reserve` px: (columns, rows, cell size).
pub(super) fn grid(ui: &Ui, reserve: f32) -> (usize, usize, Vec2) {
    let c = cell(ui);
    let avail = ui.available_size() - vec2(0.0, reserve);
    (
        (avail.x / c.x).max(1.0) as usize,
        (avail.y / c.y).max(1.0) as usize,
        c,
    )
}

/// Paints `job` at the top left of the rest of `ui`; the response senses clicks and drags.
fn paint_text(ui: &mut Ui, job: LayoutJob, reserve: f32) -> Response {
    let size = ui.available_size() - vec2(0.0, reserve);
    let (rect, r) = ui.allocate_exact_size(size, Sense::CLICK | Sense::DRAG);
    let galley = ui.painter().layout_job(job);
    ui.painter().rect_filled(rect, 4.0, Color32::from_gray(18));
    ui.painter().galley(rect.min, galley, TEXT);
    r
}

/// Line prefix (chars) highlighted at most; rows further right are highlighted on their own.
// shortcut: past this column CSV columns and log fields restart per row, upgrade with a per-line state cache
const KINDS_CAP: usize = 64 * 1024;

/// Syntax kinds per shown row: each line highlighted once, its rows take their slice.
fn screen_kinds(
    screen: &Screen,
    syntax: Option<&Syntax>,
    line0: Option<u64>,
) -> Vec<Vec<Option<Kind>>> {
    let mut st = LineState::default();
    let lines: Vec<Vec<Option<Kind>>> = (screen.lines.iter().enumerate())
        .map(|(i, src)| {
            st.line = line0.map(|n| n + i as u64);
            fmt::line_kinds(src, syntax, &mut st, TAB)
        })
        .collect();
    (screen.src.iter())
        .map(|&(i, start)| {
            lines
                .get(i)
                .and_then(|k| k.get(start..))
                .unwrap_or_default()
                .to_vec()
        })
        .collect()
}

/// Editor: kinds of line `l` from the column the returned base names, for its rows on screen
/// (`span` columns from the first one, `start`, whose text is `row`).
fn editor_kinds(
    editor: &tc_core::edit::Editor,
    syntax: Option<&Syntax>,
    st: &mut LineState,
    (l, start, row): (usize, usize, &str),
    span: usize,
) -> (usize, usize, Vec<Option<Kind>>) {
    st.line = Some(l as u64);
    let end = start + span;
    if end > KINDS_CAP {
        return (l, start, fmt::line_kinds(row, syntax, st, 1));
    }
    (
        l,
        0,
        fmt::line_kinds(&editor.line_head(l, end), syntax, st, 1),
    )
}

/// Status line text; a CSV file gets a `sep ;` button in front that cycles the separator.
fn status_line(ui: &mut Ui, app: &mut App, text: &str) {
    let sep = app.csv_sep();
    ui.horizontal(|ui| {
        if let Some(sep) = sep {
            let b = ui.small_button(format!("sep {}", fmt::sep_name(sep)));
            if b.on_hover_text("CSV separator: click for the next")
                .clicked()
            {
                app.cycle_sep();
            }
        }
        ui.label(RichText::new(text).color(MUTED));
    });
}

pub(super) fn draw_view(ui: &mut Ui, app: &mut App) {
    let status_h = ui.text_style_height(&TextStyle::Body) + 8.0;
    let Mode::View { title, .. } = &app.mode else {
        return;
    };
    ui.label(RichText::new(title).strong().color(ACCENT));
    let (cols, rows, c) = grid(ui, status_h);
    app.page = rows;
    let (search, numbers) = (app.search.clone(), app.view_numbers);
    let Mode::View { view, .. } = &mut app.mode else {
        return;
    };
    // numbers only while the top line is known, see `Viewer::top_line`
    let top = view.top_line().filter(|_| numbers && !view.hex());
    let gutter = if top.is_some() { 7 } else { 0 };
    let syntax = view.syntax.filter(|_| !view.hex());
    let line0 = view.top_line();
    let mut job = LayoutJob::default();
    let mut shown = Vec::new();
    match view.screen(rows, cols.saturating_sub(gutter)) {
        Ok(screen) => {
            let kinds = screen_kinds(&screen, syntax.as_ref(), line0);
            let mut n = top.unwrap_or(0);
            for ((first, text), k) in screen.rows.iter().zip(&kinds) {
                let first = *first;
                if top.is_some() {
                    let num = if first {
                        format!("{:>6} ", n + 1)
                    } else {
                        " ".repeat(7)
                    };
                    job.append(&num, 0.0, TextFormat::simple(mono(), MUTED));
                }
                n += u64::from(first);
                let runs = fmt::highlight(text, k, search.as_ref(), None, (0, &[]));
                push_runs(&mut job, runs);
            }
            shown = screen.rows;
        }
        Err(e) => job.append(&e.to_string(), 0.0, TextFormat::simple(mono(), MARK)),
    }
    app.view_rows = shown;
    let r = paint_text(ui, job, status_h);
    let left = r.rect.min + vec2(gutter as f32 * c.x, 0.0);
    if let Some(((r0, c0), (r1, c1))) = app.view_range() {
        for (row, (_, text)) in app.view_rows.iter().enumerate().take(r1 + 1).skip(r0) {
            let len = text.chars().count();
            let from = if row == r0 { c0 } else { 0 };
            let to = if row == r1 { c1.min(len) } else { len };
            let min = left + vec2(from as f32 * c.x, row as f32 * c.y);
            let size = vec2(to.saturating_sub(from) as f32 * c.x, c.y);
            let sel = egui::Rect::from_min_size(min, size);
            ui.painter()
                .rect_filled(sel, 0.0, SELECT_BG.gamma_multiply(0.6));
        }
    }
    let note = app.note.clone();
    status_line(ui, app, &note);
    match text_mouse(ui, &r, c) {
        Some(TextMouse::Press(row, col, extend)) if row < rows => {
            app.view_select(row, col.saturating_sub(gutter), extend);
        }
        Some(TextMouse::Word(row, col)) => app.view_select_word(row, col.saturating_sub(gutter)),
        Some(TextMouse::Line(row, _)) => app.view_select_line(row),
        _ => {}
    }
    if r.drag_stopped() || r.double_clicked() || r.triple_clicked() {
        primary::set(app.view_text());
    }
    text_menu(&r, app, false);
}

pub(super) fn draw_editor(ui: &mut Ui, app: &mut App) {
    let status_h = ui.text_style_height(&TextStyle::Body) + 8.0;
    let search = app.search.clone();
    let note = app.note.clone();
    let Some(editor) = app.mode.editor_mut() else {
        return;
    };
    ui.label(
        RichText::new(editor.path().display().to_string())
            .strong()
            .color(ACCENT),
    );
    let (cols, rows, c) = grid(ui, status_h);
    let gutter = if editor.numbers {
        editor.line_count().to_string().len() + 1
    } else {
        0
    };
    let width = cols.saturating_sub(gutter);
    editor.scroll_to_cursor(rows, width);
    let brackets = editor.brackets();
    let syntax = editor.syntax;
    let mut st = LineState {
        fence: syntax.is_some_and(|s| s.markdown()) && editor.in_fence(editor.top),
        line: None,
    };
    // kinds of the current line: (line, first column they start at, kinds)
    let mut line_kinds: Option<(usize, usize, Vec<Option<Kind>>)> = None;
    let mut job = LayoutJob::default();
    for (l, start, row) in editor.rows(rows, width) {
        if line_kinds.as_ref().is_none_or(|k| k.0 != l) {
            let span = if editor.wrap { width * rows } else { width };
            line_kinds = Some(editor_kinds(
                editor,
                syntax.as_ref(),
                &mut st,
                (l, start, &row),
                span,
            ));
        }
        let kinds = line_kinds.as_ref().map_or(&[][..], |(_, base, k)| {
            k.get(start - base..).unwrap_or_default()
        });
        if editor.numbers {
            // continuation rows of a wrapped line get a blank gutter
            let num = if start == 0 || !editor.wrap {
                format!("{:>1$} ", l + 1, gutter - 1)
            } else {
                " ".repeat(gutter)
            };
            job.append(&num, 0.0, TextFormat::simple(mono(), MUTED));
        }
        let marks: Vec<usize> = brackets
            .iter()
            .flatten()
            .filter(|p| p.0 == l)
            .filter_map(|p| p.1.checked_sub(start))
            .collect();
        let sel = editor.selection_cols(l);
        let runs = fmt::highlight(&row, kinds, search.as_ref(), sel, (start, &marks));
        push_runs(&mut job, runs);
    }
    let r = paint_text(ui, job, status_h);
    let (dy, dx) = editor.cursor_cell(width);
    if dx < width && dy < rows {
        let at = r.rect.min + vec2((gutter + dx) as f32 * c.x, dy as f32 * c.y);
        ui.painter()
            .vline(at.x, at.y..=at.y + c.y, Stroke::new(2.0, ACCENT));
    }
    let info = editor_info(editor, &note);
    status_line(ui, app, &info);
    app.page = rows;
    let cell_of = |row: usize, col: usize| {
        let col = col.checked_sub(gutter).filter(|&x| x < width);
        col.filter(|_| row < rows).map(|col| (row, col))
    };
    match text_mouse(ui, &r, c) {
        Some(TextMouse::Press(row, col, extend)) => {
            if let Some((row, col)) = cell_of(row, col) {
                app.editor_click(row, col, width, extend);
            }
        }
        Some(TextMouse::Word(row, col) | TextMouse::Line(row, col)) => {
            if let Some((row, col)) = cell_of(row, col) {
                app.editor_select_at(row, col, width, r.triple_clicked());
            }
        }
        Some(TextMouse::Middle(row, col)) => {
            if let (Some((row, col)), Some(text)) = (cell_of(row, col), primary::get()) {
                app.editor_click(row, col, width, false);
                app.on_paste(text);
            }
        }
        None => {}
    }
    if (r.drag_stopped() || r.double_clicked() || r.triple_clicked())
        && let Some(editor) = app.mode.editor_mut()
    {
        primary::set(editor.copy());
    }
    text_menu(&r, app, true);
}

/// A mouse gesture on the viewer or editor text at a cell (row, column, gutter included).
enum TextMouse {
    /// Press, or drag (extends the selection, as does Shift+press).
    Press(usize, usize, bool),
    Word(usize, usize),
    Line(usize, usize),
    Middle(usize, usize),
}

fn text_mouse(ui: &Ui, r: &Response, c: Vec2) -> Option<TextMouse> {
    let pressed = r.hovered() && ui.input(|i| i.pointer.primary_pressed());
    let (double, triple, middle) = (r.double_clicked(), r.triple_clicked(), r.middle_clicked());
    if !pressed && !r.dragged() && !double && !triple && !middle {
        return None;
    }
    let pos = r.interact_pointer_pos().or(r.hover_pos())? - r.rect.min;
    let (row, col) = (
        (pos.y / c.y).max(0.0) as usize,
        (pos.x / c.x).max(0.0) as usize,
    );
    Some(if triple {
        TextMouse::Line(row, col)
    } else if double {
        TextMouse::Word(row, col)
    } else if middle {
        TextMouse::Middle(row, col)
    } else {
        let extend = !pressed || ui.input(|i| i.modifiers.shift);
        TextMouse::Press(row, col, extend)
    })
}

/// Right-click menu on the viewer or editor text; Cut and Paste in the editor only.
fn text_menu(r: &Response, app: &mut App, editor: bool) {
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    r.context_menu(|ui| {
        if ui
            .button(RichText::new("Copy        Ctrl+C").monospace())
            .clicked()
        {
            app.on_key(ctrl('c'));
        }
        if editor
            && ui
                .button(RichText::new("Cut         Ctrl+X").monospace())
                .clicked()
        {
            app.on_key(ctrl('x'));
        }
        if editor
            && ui
                .button(RichText::new("Paste       Ctrl+V").monospace())
                .clicked()
            && let Some(text) = crate::system_text()
        {
            app.on_paste(text);
        }
        if ui
            .button(RichText::new("Select all  Ctrl+A").monospace())
            .clicked()
        {
            if editor {
                app.on_key(ctrl('a'));
            } else {
                app.view_select_all();
            }
        }
    });
}
