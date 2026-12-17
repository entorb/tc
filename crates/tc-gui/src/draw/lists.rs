use super::dialogs::apply;
use super::tools::panel_head;
use super::tools::sync_options;
use super::widgets::{cell, click_table, left, line_chart, line_edit, page_rows, right};
use super::{ACCENT, MARK, MUTED, SYNC_DIFF, SYNC_LEFT, SYNC_RIGHT, TEXT};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, ProgressBar, Rect, RichText, Sense, Shape,
    Stroke, StrokeKind, Ui, epaint::Mesh, vec2,
};
use egui_extras::{Column, TableRow};
use std::sync::Arc;
use tc_core::cmdline::LineEdit;
use tc_core::edit::human;
use tc_core::ncdu::treemap::Tile;
use tc_core::sync::Status;
use tc_core::top::ProcSort;
use tc_gui::app::Top;
use tc_gui::app::{App, Mode, Ncdu};
use tc_gui::fmt::{
    self, NcduCols, found_cols, found_title, ncdu_cols, ncdu_footer, ncdu_title, sync_comment,
    sync_footer, sync_title,
};
use tc_gui::fmt::{top_charts, top_core_charts, top_footer, top_header, top_prompt, top_title};
use tc_gui::{KeyCode, KeyEvent, KeyModifiers};
pub(super) fn draw_found(ui: &mut Ui, app: &mut App) {
    let Mode::Found(f) = &mut app.mode else {
        return;
    };
    panel_head(ui, "Find results", Some(found_title(f)));
    let (row_h, h) = page_rows(ui);
    let start = f.sel / h * h;
    let rows: Vec<[String; 2]> = f.shown().skip(start).take(h).map(found_cols).collect();
    let cols = [Column::exact(80.0), Column::remainder().clip(true)];
    let (clicked, _) = click_table(
        ui,
        &cols,
        &["Size", "Path"],
        &[0],
        (row_h, start, rows.len(), f.sel),
        |row, i| {
            let [size, text] = &rows[i - start];
            row.col(|ui| right(ui, size.as_str()));
            row.col(|ui| left(ui, text.as_str()));
        },
    );
    app.page = h;
    if let Some((k, double)) = clicked {
        f.sel = k;
        if double {
            app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        }
    }
}

/// Sync Dirs: the options on top, the files that differ below.
pub(super) fn draw_sync(ui: &mut Ui, app: &mut App) {
    let Mode::Sync(s) = &mut app.mode else {
        return;
    };
    panel_head(ui, "Sync Dirs", Some(sync_title(s)));
    let act = sync_options(ui, s);
    app.page = sync_rows(ui, s);
    apply(app, act);
}

/// The listed files from the top row that fit; returns the rows per page.
fn sync_rows(ui: &mut Ui, s: &tc_gui::app::Sync) -> usize {
    let today = jiff::ZonedDateTime::now().date();
    let (row_h, h) = page_rows(ui);
    let start = s.top;
    let nodate = s.ignore_date();
    let rows: Vec<(String, Status, String)> = (s.shown().skip(start).take(h))
        .map(|(it, st)| {
            let name = it.name.to_string_lossy().into_owned();
            (name, st, sync_comment(it, nodate, today))
        })
        .collect();
    let cols = [
        Column::exact(300.0).clip(true),
        Column::exact(50.0),
        Column::remainder().clip(true),
    ];
    click_table(
        ui,
        &cols,
        &["Name", "Status", "Comment"],
        &[],
        (row_h, start, rows.len(), usize::MAX),
        |row, i| sync_cells(row, &rows[i - start]),
    );
    h
}

/// Status icon color: only on the left blue, only on the right green, differs red.
pub(super) fn sync_color(st: Status) -> Color32 {
    match st {
        Status::LeftOnly => SYNC_LEFT,
        Status::RightOnly => SYNC_RIGHT,
        Status::Differs => SYNC_DIFF,
        Status::Equal => TEXT,
    }
}

fn sync_cells(row: &mut TableRow, (name, st, comment): &(String, Status, String)) {
    row.col(|ui| left(ui, name.as_str()));
    row.col(|ui| {
        let icon = RichText::new(st.icon()).color(sync_color(*st));
        ui.centered_and_justified(|ui| ui.label(icon));
    });
    row.col(|ui| left(ui, comment.as_str()));
}

/// Status line of Dir Size (totals or its `:` prompt) and processes (footer or prompt).
pub(super) fn status_line(ui: &mut Ui, app: &App) {
    match (&app.mode, &app.ncdu) {
        (Mode::Top(p), _) => match top_prompt(p) {
            Some((label, l)) => prompt(ui, label, l),
            None => {
                ui.label(RichText::new(top_footer(p)).color(MUTED));
            }
        },
        (Mode::Ncdu(st), _) => {
            ui.label(RichText::new(ncdu_footer(st)).color(MUTED));
        }
        (Mode::Sync(s), _) => {
            ui.label(RichText::new(sync_footer(s)).color(MUTED));
        }
        (Mode::Db(v), _) => {
            ui.label(RichText::new(fmt::db_status(v)).color(MUTED));
        }
        (Mode::Cmd(l), Some(st)) => prompt(ui, &format!("{}> ", st.path().display()), l),
        _ => {}
    }
}

/// `label` and the line being typed.
pub(super) fn prompt(ui: &mut Ui, label: &str, l: &LineEdit) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).strong());
        line_edit(ui, l);
    });
}

/// Window width from which Dir Size shows the treemap beside the list.
const MAP_MIN_WIDTH: f32 = 700.0;

/// Click in Dir Size: table row, double click, and on the treemap the tile and right button.
struct Click {
    row: usize,
    double: bool,
    tile: Option<Vec<usize>>,
    delete: bool,
}

/// Treemap of the browsed directory; `Some` when a tile was clicked.
fn ncdu_chart(ui: &mut Ui, st: &mut Ncdu) -> Option<Click> {
    let size = vec2(ui.available_width(), ui.available_height().max(50.0));
    let (resp, painter) = ui.allocate_painter(size, Sense::click());
    let rect = resp.rect;
    st.treemap(rect.width(), rect.height(), u8::MAX, 4.0, 2.0);
    let sel = st.selected_index();
    let at = |t: &Tile| Rect::from_min_size(rect.min + vec2(t.x, t.y), vec2(t.w, t.h));
    painter.add(Shape::Mesh(tiles_mesh(ui.ctx(), rect, st.tiles())));
    let dir = st.current();
    for t in st.tiles().iter().filter(|t| t.depth == 0) {
        let r = at(t);
        if r.width() >= 40.0 && r.height() >= 14.0 {
            let name = dir.children[t.top].name.to_string_lossy();
            painter.with_clip_rect(r).text(
                r.min + vec2(3.0, 1.0),
                Align2::LEFT_TOP,
                name,
                FontId::monospace(11.0),
                Color32::BLACK,
            );
        }
    }
    if let Some(t) = st
        .tiles()
        .iter()
        .find(|t| t.depth == 0 && Some(t.top) == sel)
    {
        painter.rect_stroke(at(t), 0.0, Stroke::new(2.0, ACCENT), StrokeKind::Inside);
    }
    if let Some(t) = st.picked_tile().filter(|t| t.depth > 0) {
        painter.rect_stroke(
            at(t),
            0.0,
            Stroke::new(2.0, Color32::WHITE),
            StrokeKind::Inside,
        );
    }
    let hit_at = |p: Pos2| {
        let (x, y) = (p.x - rect.min.x, p.y - rect.min.y);
        Some((st.map_row(x, y)?, st.map_pick(x, y)))
    };
    let delete = resp.secondary_clicked();
    let hit = resp
        .interact_pointer_pos()
        .filter(|_| resp.clicked() || delete)
        .and_then(hit_at);
    let tip = resp
        .hover_pos()
        .and_then(|p| st.map_node(p.x - rect.min.x, p.y - rect.min.y))
        .map(|(rel, n)| fmt::ncdu_tip(&rel, n));
    if let Some(tip) = tip {
        resp.clone().on_hover_text_at_pointer(tip);
    }
    hit.map(|(row, tile)| Click {
        row,
        double: resp.double_clicked(),
        tile,
        delete,
    })
}

/// Tiles as one mesh (outline quad, fill quad inset by 1 px), rebuilt only when the tiles or
/// the area changed: re-tessellating thousands of stroked rects every frame costs a CPU core.
fn tiles_mesh(ctx: &egui::Context, rect: Rect, tiles: &[Tile]) -> Arc<Mesh> {
    // `Arc`: `get_temp` clones what it returns, every frame
    type Cached = (Rect, Arc<[Tile]>, Arc<Mesh>);
    let id = egui::Id::unique("ncdu-treemap-mesh");
    if let Some(mesh) = ctx.data(|d| {
        d.get_temp::<Cached>(id)
            .filter(|(r, t, _)| *r == rect && **t == *tiles)
            .map(|c| c.2)
    }) {
        return mesh;
    }
    let mut mesh = Mesh::default();
    let outline = Color32::from_rgb(20, 20, 20);
    for t in tiles {
        let r = Rect::from_min_size(rect.min + vec2(t.x, t.y), vec2(t.w, t.h));
        let (red, g, b) = fmt::kind_rgb(t.kind, t.depth % 2);
        let fill = Color32::from_rgb(red, g, b);
        if r.width() > 2.0 && r.height() > 2.0 {
            mesh.add_colored_rect(r, outline);
            mesh.add_colored_rect(r.shrink(1.0), fill);
        } else {
            mesh.add_colored_rect(r, fill);
        }
    }
    let mesh = Arc::new(mesh);
    ctx.data_mut(|d| d.insert_temp::<Cached>(id, (rect, tiles.into(), mesh.clone())));
    mesh
}

pub(super) fn draw_ncdu(ui: &mut Ui, app: &mut App) {
    let (st, cmd): (&mut Ncdu, Option<&LineEdit>) = match (&mut app.mode, &mut app.ncdu) {
        (Mode::Ncdu(st), _) => (st, None),
        (Mode::Cmd(l), Some(st)) => (st, Some(&*l)),
        _ => return,
    };
    panel_head(ui, "Dir Size", Some(ncdu_title(st)));
    let (row_h, h) = page_rows(ui);
    let start = st.sel / h * h;
    let rows: Vec<NcduCols> = st
        .shown()
        .skip(start)
        .take(h)
        .map(|n| ncdu_cols(st, n))
        .collect();
    let sel = st.sel;
    let size = if st.by_files { "Files" } else { "Size" };
    let list = |ui: &mut Ui| {
        let cols = [
            Column::exact(10.0),
            Column::exact(62.0),
            Column::exact(50.0),
            Column::exact(100.0),
            Column::remainder().clip(true),
        ];
        let titles = ["", size, "Share", "", "Name"];
        click_table(
            ui,
            &cols,
            &titles,
            &[1, 2],
            (row_h, start, rows.len(), sel),
            |row, i| ncdu_cells(row, &rows[i - start]),
        )
        .0
        .map(|(row, double)| Click {
            row,
            double,
            tile: None,
            delete: false,
        })
    };
    let width = ui.available_width();
    let clicked = if width >= MAP_MIN_WIDTH {
        let rows_w = width * 0.5;
        ui.horizontal_top(|ui| {
            let left = ui
                .vertical(|ui| {
                    ui.set_max_width(rows_w);
                    list(ui)
                })
                .inner;
            left.or(ncdu_chart(ui, st))
        })
        .inner
    } else {
        list(ui)
    };
    let idle = cmd.is_none() && st.confirm.is_none();
    app.page = h;
    if let Some(c) = clicked.filter(|_| idle) {
        st.sel = c.row;
        match c.tile {
            Some(tile) if c.delete => st.delete_tile(&tile),
            tile => st.set_pick(tile),
        }
        if c.double {
            app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        }
    }
}

fn ncdu_cells(row: &mut TableRow, c: &NcduCols) {
    row.col(|ui| {
        if c.marked {
            cell(ui, false, |ui| ui.label(RichText::new("*").color(MARK)));
        }
    });
    row.col(|ui| right(ui, c.value.as_str()));
    row.col(|ui| right(ui, format!("{:.1}%", c.share * 100.0)));
    row.col(|ui| {
        ui.add(
            ProgressBar::new(c.share as f32)
                .desired_width(ui.available_width())
                .corner_radius(CornerRadius::ZERO),
        );
    });
    row.col(|ui| left(ui, c.name.as_str()));
}

/// Process monitor: title, summary, column titles (click sorts), page of rows (click selects).
pub(super) fn draw_top(ui: &mut Ui, app: &mut App) {
    let Mode::Top(p) = &mut app.mode else {
        return;
    };
    panel_head(ui, "Processes", Some(top_title(p)));
    ui.label(RichText::new(top_header(p)).color(TEXT));
    let chart_key = top_chart_strip(ui, p);
    let (row_h, h) = page_rows(ui);
    let start = p.sel / h * h;
    let shown = p.rows.len().saturating_sub(start).min(h);
    let cols = [
        ("PID", Some(('p', ProcSort::Pid))),
        ("User", Some(('u', ProcSort::User))),
        ("CPU %", Some(('c', ProcSort::Cpu))),
        ("Memory", Some(('m', ProcSort::Mem))),
        ("Min", Some(('r', ProcSort::Run))),
        ("Name", Some(('n', ProcSort::Name))),
        ("Command", Some(('o', ProcSort::Cmd))),
    ];
    let c = &p.crit;
    // a column shows 🔍 while its filter field is set
    // the text filter matches the id, the name and the command
    let filtered = [
        !c.text.is_empty(),
        false,
        c.min_cpu > 0.0,
        c.min_mem > 0,
        c.min_run > 0,
        !c.text.is_empty(),
        !c.text.is_empty(),
    ];
    let titles: Vec<String> = (cols.iter().zip(filtered))
        .map(|((title, key), f)| {
            let icon = if f { " 🔍" } else { "" };
            let arrow = match key {
                Some((_, s)) if *s == p.sort && p.desc => " ⏷",
                Some((_, s)) if *s == p.sort => " ⏶",
                _ => "",
            };
            format!("{title}{icon}{arrow}")
        })
        .collect();
    let fixed = |w| Column::initial(w).at_least(30.0).clip(true).resizable(true);
    let mut widths = [
        fixed(70.0),
        fixed(110.0),
        fixed(70.0),
        fixed(90.0),
        fixed(70.0),
        fixed(140.0),
        Column::remainder().clip(true),
    ];
    let procs = &p.snap.procs;
    let rows = &p.rows;
    // the memory groups take the Command column's place
    let n = if p.mem_groups.is_some() { 6 } else { 7 };
    if n == 6 {
        widths[5] = Column::remainder().clip(true);
    }
    let (avail_w, avail_h) = (ui.available_width(), ui.available_height());
    let (clicked, head) = ui
        .horizontal_top(|ui| {
            let table_w = if n == 6 { avail_w * 0.6 } else { avail_w };
            let down = egui::Layout::top_down(egui::Align::Min);
            // own id: resized widths must not mix with another screen's table state
            let r = ui.allocate_ui_with_layout(vec2(table_w, avail_h), down, |ui| {
                ui.push_id(("top_table", n), |ui| {
                    click_table(
                        ui,
                        &widths[..n],
                        &titles[..n],
                        &[0, 2, 3, 4],
                        (row_h, start, shown, p.sel),
                        |row, i| proc_cells(row, &procs[rows[i]], n),
                    )
                })
                .inner
            });
            if let Some(g) = &p.mem_groups {
                ui.separator();
                ui.allocate_ui_with_layout(ui.available_size(), down, |ui| {
                    ui.label(
                        RichText::new("Memory per process name")
                            .strong()
                            .color(TEXT),
                    );
                    // the heading takes one row
                    mem_groups_table(ui, g, row_h, h.saturating_sub(1).max(1));
                });
            }
            r.inner
        })
        .inner;
    let clicked = clicked.map(|(i, _)| i);
    let sort = head.and_then(|k| cols[k].1).map(|(c, _)| c);
    let idle = p.idle();
    if let Some(k) = clicked.filter(|_| idle) {
        p.sel = k;
    }
    app.page = h;
    if let Some(c) = sort.filter(|_| idle) {
        app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    if let Some(k) = chart_key.filter(|_| idle) {
        app.on_key(KeyEvent::new(k, KeyModifiers::NONE));
    }
}

/// Memory per process name: name, sum and a bar scaled to the largest, `h` rows.
fn mem_groups_table(ui: &mut Ui, groups: &[(String, u64)], row_h: f32, h: usize) {
    let max = groups.first().map_or(1, |g| g.1.max(1)) as f32;
    let cols = [
        Column::initial(140.0)
            .at_least(30.0)
            .clip(true)
            .resizable(true),
        Column::exact(90.0),
        Column::remainder(),
    ];
    let shown = groups.len().min(h);
    ui.push_id("top_mem_groups", |ui| {
        // rows are not selectable: `sel` past the end
        click_table(
            ui,
            &cols,
            &["Name", "Memory", ""],
            &[1],
            (row_h, 0, shown, usize::MAX),
            |row, i| {
                let (name, mem) = &groups[i];
                row.col(|ui| left(ui, name.as_str()));
                row.col(|ui| right(ui, human(*mem)));
                row.col(|ui| {
                    cell(ui, false, |ui| {
                        ui.add(
                            ProgressBar::new(*mem as f32 / max)
                                .desired_width(ui.available_width())
                                .corner_radius(CornerRadius::ZERO),
                        )
                    });
                });
            },
        );
    });
}

/// Process monitor charts: CPU, memory, network, disk in one row, then while `p.cores` a
/// chart per core (at most 2 rows, they shrink to fit). Returns the key of a clicked chart:
/// F2 for CPU, F3 for memory.
fn top_chart_strip(ui: &mut Ui, p: &Top) -> Option<KeyCode> {
    const CHART_H: f32 = 70.0;
    const TILE_MIN_W: f32 = 60.0;
    let gap = ui.spacing().item_spacing.x;
    let w = ui.available_width();
    let main = top_charts(p);
    let cw = (w - gap * (main.len() - 1) as f32) / main.len() as f32;
    let clicked = ui
        .horizontal(|ui| {
            let cpu = line_chart(ui, &main[0], vec2(cw, CHART_H), 12.0)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("F2: show / hide one chart per core");
            let mem = line_chart(ui, &main[1], vec2(cw, CHART_H), 12.0)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("F3: show / hide memory per process name");
            for c in &main[2..] {
                line_chart(ui, c, vec2(cw, CHART_H), 12.0);
            }
            if cpu.clicked() {
                Some(KeyCode::F(2))
            } else {
                mem.clicked().then_some(KeyCode::F(3))
            }
        })
        .inner;
    if !p.cores {
        ui.add_space(2.0);
        return clicked;
    }
    let cores = top_core_charts(p);
    let n = cores.len();
    let cols = if n as f32 * (TILE_MIN_W + gap) <= w + gap {
        n
    } else {
        n.div_ceil(2)
    };
    let tw = (w - gap * cols.saturating_sub(1) as f32) / cols.max(1) as f32;
    for row in cores.chunks(cols.max(1)) {
        ui.horizontal(|ui| {
            for c in row {
                line_chart(ui, c, vec2(tw, CHART_H), 12.0);
            }
        });
    }
    ui.add_space(2.0);
    clicked
}

/// The first `n` cells of a process row.
fn proc_cells(row: &mut TableRow, q: &tc_core::top::Proc, n: usize) {
    row.col(|ui| right(ui, q.pid.to_string()));
    row.col(|ui| left(ui, q.user.as_str()));
    row.col(|ui| right(ui, format!("{:.1}", q.cpu)));
    row.col(|ui| right(ui, human(q.mem)));
    row.col(|ui| right(ui, (q.run / 60).to_string()));
    row.col(|ui| left(ui, q.name.as_str()));
    if n > 6 {
        row.col(|ui| left(ui, q.cmd.as_str()));
    }
}
