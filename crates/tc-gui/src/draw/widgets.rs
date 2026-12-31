//! Reusable egui pieces: text fields, list rows, table cells and click tables.
//! Check here before writing a new helper; shared ones go here.

use super::{ACCENT, MARK, MUTED, TEXT, mono};
use crate::keys;
use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{
    self, Align, Align2, Button, Color32, Context, CornerRadius, Event, FontId, Id, Label, Layout,
    Mesh, Pos2, RichText, Sense, Shape, Stroke, StrokeKind, TextEdit, TextStyle, Ui, Vec2, pos2,
    vec2,
};
use egui_extras::{Column, TableBuilder, TableRow};
use std::borrow::Cow;
use tc_core::cmdline::LineEdit;
use tc_gui::app::App;
use tc_gui::fmt::Chart;
/// Single-line text of `l` with a caret at its cursor.
pub(super) fn line_edit(ui: &mut Ui, l: &LineEdit) {
    text_box(ui, l, true);
}

/// `l` as a native egui text field. A focused field edits itself (typing, IME, selection,
/// clipboard, caret and delete keys); the app gets text and caret back through `apply_field`
/// and runs its per-key side effects. Enter, Esc, Tab, arrows up/down and F-keys stay with the
/// app: they are hidden from the field. The field takes keys one frame after it appeared
/// (`field_active`), so the key that opened a prompt is not typed into it.
/// `focused`: the field has egui focus (caret, IME window); else a click on it reports `clicked`.
pub(super) fn text_box(ui: &mut Ui, l: &LineEdit, focused: bool) -> egui::Response {
    let ctx = ui.ctx().clone();
    let id = ui.next_auto_id();
    let own = focused && !l.secret;
    let active = own && field_active(&ctx);
    if own {
        let now = ctx.cumulative_pass_nr();
        let flag = field_flag_id(&ctx);
        ctx.data_mut(|d| d.insert_temp(flag, now));
    }
    let caret = l.text[..l.cur].chars().count();
    // the app changed the text (history, Ctrl+U): its caret wins; else egui keeps its selection
    let seen_id = id.with("seen");
    let seen: Option<String> = ctx.data(|d| d.get_temp(seen_id));
    if seen.as_deref() != Some(l.text.as_str()) {
        let mut state = TextEdit::load_state(&ctx, id).unwrap_or_default();
        let one = CCursorRange::one(CCursor::new(caret));
        state.cursor.set_char_range(Some(one));
        TextEdit::store_state(&ctx, id, state);
    }
    if focused {
        ctx.memory_mut(|m| m.request_focus(id));
    }
    let mut text = l.text.clone();
    let edit = TextEdit::singleline(&mut text)
        .id(id)
        .font(mono())
        .desired_width(f32::INFINITY);
    let out = filter_events(ui, active, |ui| edit.show(ui));
    let r = out.response.response;
    ctx.data_mut(|d| d.insert_temp(seen_id, text.clone()));
    if !focused && r.has_focus() {
        r.surrender_focus();
    }
    // hand typing and mouse caret to the app (see `apply_field`)
    if focused
        && let Some(c) = out.state.cursor.char_range()
        && (text != l.text || c.primary.index.0 != caret)
    {
        let edited = (text, c.primary.index.0);
        let slot = field_edit_id(&ctx);
        ctx.data_mut(|d| d.insert_temp(slot, edited));
    }
    r
}

/// Runs `f` with this frame's keyboard events hidden (they went to `App::on_key` already);
/// `keep`: the ones a text field handles itself stay.
fn filter_events<R>(ui: &mut Ui, keep: bool, f: impl FnOnce(&mut Ui) -> R) -> R {
    let (all, alt) = ui
        .ctx()
        .input(|i| (i.events.clone(), i.modifiers.alt && !i.modifiers.ctrl));
    let rest = (all.iter())
        .filter(|e| !is_key_input(e) || (keep && keys::field_event(e, alt)))
        .cloned()
        .collect();
    ui.ctx().input_mut(|i| i.events = rest);
    let out = f(ui);
    ui.ctx().input_mut(|i| i.events = all);
    out
}

fn is_key_input(e: &Event) -> bool {
    matches!(
        e,
        Event::Text(_)
            | Event::Key { .. }
            | Event::Paste(_)
            | Event::Cut
            | Event::Copy
            | Event::Ime(_)
    )
}

fn field_edit_id(ctx: &Context) -> Id {
    Id::unique(("tc-field-edit", ctx.viewport_id()))
}

fn field_flag_id(ctx: &Context) -> Id {
    Id::unique(("tc-field-pass", ctx.viewport_id()))
}

/// A text field handled the keys last frame: the app skips what the field edits itself.
pub(crate) fn field_active(ctx: &Context) -> bool {
    let flag = field_flag_id(ctx);
    let seen: Option<u64> = ctx.data(|d| d.get_temp(flag));
    seen.is_some_and(|n| n + 1 == ctx.cumulative_pass_nr())
}

/// Text and caret (chars) a field edited this frame, taken.
pub(super) fn take_field_edit(ctx: &Context) -> Option<(String, usize)> {
    let slot = field_edit_id(ctx);
    ctx.data_mut(|d| d.remove_temp(slot))
}

/// Masked password row owns all keys itself: drop any `field_active` flag and widget edit
/// slot left by another field earlier in this frame (mouse focus switch between rows).
pub(super) fn clear_field_active(ctx: &Context) {
    let flag = field_flag_id(ctx);
    ctx.data_mut(|d| d.remove_temp::<u64>(flag));
    take_field_edit(ctx);
}

/// Edit of the focused field goes into the app's prompt.
pub(super) fn apply_field(ctx: &Context, app: &mut App) {
    if let Some((text, caret)) = take_field_edit(ctx) {
        app.set_line(text, caret);
    }
}

/// Full-width selectable list row (egui look); not focusable, so keys stay with the app.
pub(super) fn list_button(
    ui: &mut Ui,
    text: impl Into<String>,
    selected: bool,
    mono_font: bool,
) -> egui::Response {
    let mut t = RichText::new(text);
    if mono_font {
        t = t.font(mono());
    }
    ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
        ui.add(
            Button::selectable(selected, t)
                .sense(Sense::CLICK)
                .truncate(),
        )
    })
    .inner
}

/// Table cell content, vertically centered so every cell of a row shares one baseline;
/// `right` for number columns. Use for every header and body cell next to a right-aligned one.
pub(super) fn cell<R>(ui: &mut Ui, right: bool, add: impl FnOnce(&mut Ui) -> R) -> R {
    let layout = if right {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };
    ui.with_layout(layout, add).inner
}

/// Row height and rows per page of a table below a title (page-wise: only the page holding the cursor is built).
pub(super) fn page_rows(ui: &Ui) -> (f32, usize) {
    let row_h = ui.text_style_height(&TextStyle::Body) + 6.0;
    // egui_extras adds the item spacing under every row
    let step = row_h + ui.spacing().item_spacing.y;
    let h = ((ui.available_height() / step) as usize)
        .saturating_sub(1)
        .max(1);
    (row_h, h)
}

pub(super) fn right(ui: &mut Ui, text: impl Into<String>) {
    cell(ui, true, |ui| ui.label(text.into()));
}

pub(super) fn left(ui: &mut Ui, text: impl Into<String>) {
    cell(ui, false, |ui| ui.add(Label::new(text.into()).truncate()));
}

/// Header cells; the columns in `right_cols` are right-aligned. Returns the clicked column.
pub(super) fn head_row<S: AsRef<str>>(
    mut head: TableRow,
    titles: &[S],
    right_cols: &[usize],
) -> Option<usize> {
    let mut clicked = None;
    for (k, title) in titles.iter().enumerate() {
        head.col(|ui| {
            let t = RichText::new(title.as_ref()).strong().color(MUTED);
            let add = |ui: &mut Ui| ui.add(Label::new(t).sense(Sense::CLICK)).clicked();
            if cell(ui, right_cols.contains(&k), add) {
                clicked = Some(k);
            }
        });
    }
    clicked
}

/// Click table of `shown` rows from `start`; `fill` draws one row's cells.
/// Returns `Some((index, double))` on a row click and the clicked header column.
pub(super) fn click_table<S: AsRef<str>>(
    ui: &mut Ui,
    cols: &[Column],
    titles: &[S],
    right_cols: &[usize],
    (row_h, start, shown, sel): (f32, usize, usize, usize),
    mut fill: impl FnMut(&mut TableRow, usize),
) -> (Option<(usize, bool)>, Option<usize>) {
    let (mut clicked, mut head_click) = (None, None);
    let mut table = TableBuilder::new(ui)
        .striped(false)
        .vscroll(false)
        .sense(Sense::CLICK);
    for c in cols {
        table = table.column(*c);
    }
    table
        .header(row_h, |head| {
            head_click = head_row(head, titles, right_cols)
        })
        .body(|body| {
            body.rows(row_h, shown, |mut row| {
                let i = start + row.index();
                row.set_selected(i == sel);
                fill(&mut row, i);
                let r = row.response();
                if r.clicked() || r.double_clicked() {
                    clicked = Some((i, r.double_clicked()));
                }
            });
        });
    (clicked, head_click)
}

/// Line chart in a framed box of `size`: each line spans the full width (oldest point left),
/// scaled from 0 to `c.max`, with a light fill below; the title sits top left, above the lines.
pub(super) fn line_chart(ui: &mut Ui, c: &Chart, size: Vec2, font: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::ZERO, Color32::from_gray(20));
    // lines stay below the title
    let plot = rect.with_min_y(rect.top() + font + 4.0);
    for (line, color) in c.lines.iter().zip([ACCENT, MARK]) {
        let line = peaks(line, plot.width() as usize);
        let n = line.len().saturating_sub(1).max(1) as f32;
        let pts: Vec<Pos2> = (line.iter().enumerate())
            .map(|(i, &v)| {
                let y = (v / c.max).clamp(0.0, 1.0);
                pos2(
                    plot.left() + plot.width() * i as f32 / n,
                    plot.bottom() - plot.height() * y,
                )
            })
            .collect();
        p.add(area(&pts, rect.bottom(), color.gamma_multiply(0.25)));
        p.add(Shape::line(pts, Stroke::new(1.5, color)));
    }
    p.rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, MUTED),
        StrokeKind::Inside,
    );
    p.text(
        rect.left_top() + vec2(4.0, 2.0),
        Align2::LEFT_TOP,
        &c.title,
        FontId::proportional(font),
        TEXT,
    );
    resp
}

/// `line` cut to at most `max` values (at least 2), each the largest of its stretch: a chart
/// shows no more than one per point of width, and every value is tessellated every frame.
fn peaks(line: &[f32], max: usize) -> Cow<'_, [f32]> {
    let (len, max) = (line.len(), max.max(2));
    if len <= max {
        return line.into();
    }
    (0..max)
        .map(|i| {
            let part = &line[i * len / max..(i + 1) * len / max];
            part.iter().copied().fold(f32::MIN, f32::max)
        })
        .collect()
}

/// Filled area between the polyline `pts` and the horizontal line at `bottom`.
fn area(pts: &[Pos2], bottom: f32, color: Color32) -> Mesh {
    let mut m = Mesh::default();
    for w in pts.windows(2) {
        let i = m.vertices.len() as u32;
        for v in [w[0], w[1], pos2(w[1].x, bottom), pos2(w[0].x, bottom)] {
            m.colored_vertex(v, color);
        }
        m.add_triangle(i, i + 1, i + 2);
        m.add_triangle(i, i + 2, i + 3);
    }
    m
}

#[cfg(test)]
mod tests {
    use super::peaks;

    #[test]
    fn long_chart_lines_keep_their_peaks() {
        let mut line = vec![1.0; 500];
        line[321] = 9.0;
        let cut = peaks(&line, 60);
        assert_eq!(cut.len(), 60);
        assert_eq!(cut.iter().filter(|&&v| v == 9.0).count(), 1);
        assert_eq!(*peaks(&[1.0, 2.0], 60), [1.0, 2.0]);
        assert_eq!(*peaks(&[1.0, 3.0, 2.0], 0), [1.0, 3.0]);
    }
}
