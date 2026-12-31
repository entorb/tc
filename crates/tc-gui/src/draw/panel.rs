use super::widgets::{cell, line_edit};
use super::{ACCENT, ARCHIVE, LINK, Look, MARK, MUTED, TEXT, icons};
use eframe::egui::{
    self, Align, Button, Color32, Label, Layout, RichText, Sense, Stroke, TextStyle, Ui,
};
use egui_extras::{Column, TableBuilder};
use tc_core::panel::{Panel, SortKey};
use tc_gui::app::{App, ENTRY_MENU, Mode};
use tc_gui::fmt::{entry_cols, panel_info, panel_title};
use tc_gui::{KeyCode, KeyEvent, KeyModifiers};
enum Action {
    Sort(SortKey),
    /// Entry, Shift / Ctrl held, double click.
    Click(usize, KeyModifiers, bool),
    /// Middle click: the entry's directory in a new tab.
    NewTab(usize),
    Tab(usize),
    CloseTab(usize),
    /// Title button: activate the panel, then run the key.
    Key(KeyCode, KeyModifiers),
    /// Click on the path title: edit it in place.
    EditPath,
    /// Mouse drag of files starts on the entry.
    DragStart(usize),
}

pub(super) fn draw_panel(
    ui: &mut Ui,
    app: &mut App,
    look: &mut Look,
    i: usize,
    today: jiff::civil::Date,
) {
    let active = i == app.active;
    let row_h = ui.text_style_height(&TextStyle::Body) + 6.0;
    let mods = ui.input(|inp| click_mods(inp.modifiers));
    let mut action = None;
    let stroke = if active {
        Stroke::new(1.0, ACCENT)
    } else {
        Stroke::new(1.0, MUTED)
    };
    let mut rows = 1;
    let frame = egui::Frame::group(ui.style())
        .stroke(stroke)
        .show(ui, |ui| {
            tab_bar(ui, app, i, &mut action);
            title_row(ui, app, i, &mut action);
            // egui_extras fills the row under the pointer; only the active cursor row is highlighted
            ui.visuals_mut().widgets.hovered.bg_fill = Color32::TRANSPARENT;
            let height = (ui.available_height() - 2.0 * row_h - 8.0).max(row_h);
            rows = ((height / row_h) as usize).saturating_sub(1).max(1);
            let panel = &app.panels[i];
            let cursor = panel.cursor();
            let mut table = TableBuilder::new(ui)
                .id_salt(i)
                .striped(true)
                .auto_shrink([false, false])
                .sense(Sense::CLICK | Sense::DRAG)
                .animate_scrolling(false)
                .min_scrolled_height(height)
                .max_scroll_height(height)
                .column(Column::remainder().clip(true))
                .column(Column::exact(80.0))
                .column(Column::exact(120.0));
            if look.cursor[i] != Some(cursor) {
                look.cursor[i] = Some(cursor);
                table = table.scroll_to_row(cursor, None);
            }
            table
                .header(row_h, |h| header_cols(h, panel.sort(), &mut action))
                .body(|body| {
                    body.rows(row_h, panel.entries().len(), |row| {
                        let idx = row.index();
                        let e = &panel.entries()[idx];
                        let color = entry_color(panel, e);
                        let cols = entry_cols(app, i, e, today);
                        let cursor_row = active && idx == cursor;
                        entry_row(row, (e.is_dir, color, cols), cursor_row, mods, &mut action);
                    });
                });
            ui.add(Label::new(RichText::new(panel_info(app, i)).color(MUTED)).truncate());
        });
    app.page = rows;
    look.panels[i] = Some(frame.response.rect);
    // a click anywhere in the panel (empty rows, title, status) activates it
    if action.is_none()
        && ui.input(|inp| inp.pointer.primary_pressed())
        && frame.response.contains_pointer()
    {
        app.focus_panel(i);
    }
    // a click beside the open F9 menu only closes it
    match action.filter(|_| !matches!(app.mode, Mode::Menu(..))) {
        Some(Action::Sort(key)) => app.sort_by(i, key),
        Some(Action::Click(idx, mods, double)) => app.click_entry(i, idx, mods, double),
        Some(Action::NewTab(idx)) => app.open_tab(i, idx),
        Some(Action::Tab(k)) => app.select_tab(i, k),
        Some(Action::CloseTab(k)) => app.close_tab(i, k),
        Some(Action::EditPath) => app.path_edit_open(i),
        Some(Action::DragStart(idx)) => app.drag_start(i, idx),
        Some(Action::Key(code, mods)) => {
            app.focus_panel(i);
            if app.active == i && matches!(app.mode, Mode::Normal) {
                app.on_key(KeyEvent::new(code, mods));
            }
        }
        None => {}
    }
}

/// Panel title buttons, right to left.
pub(super) const BUTTONS: [(&str, &str, KeyCode, KeyModifiers); 4] = [
    (
        "🕓",
        "Directory history (Alt+Down)",
        KeyCode::Down,
        KeyModifiers::ALT,
    ),
    (
        "★",
        "Bookmarks: go, add, edit (Ctrl+D)",
        KeyCode::Char('d'),
        KeyModifiers::CONTROL,
    ),
    (
        "✚",
        "New tab (Ctrl+T)",
        KeyCode::Char('t'),
        KeyModifiers::CONTROL,
    ),
    (
        "📋",
        "Copy path (Ctrl+Shift+C)",
        KeyCode::Char('C'),
        KeyModifiers::CONTROL.union(KeyModifiers::SHIFT),
    ),
];

/// Path title (a click edits it, Alt+D), with the copy, new tab, bookmarks and directory history
/// buttons at its right end.
fn title_row(ui: &mut Ui, app: &App, i: usize, action: &mut Option<Action>) {
    let title = RichText::new(panel_title(app, i, false)).strong();
    let title = if i == app.active {
        title.color(ACCENT)
    } else {
        title
    };
    // one row high: a bare `with_layout` takes the whole panel height and leaves none for the files
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        for (icon, tip, code, mods) in BUTTONS {
            let b = Button::new(RichText::new(icon).font(icons())).frame(false);
            if ui.add(b.sense(Sense::CLICK)).on_hover_text(tip).clicked() {
                *action = Some(Action::Key(code, mods));
            }
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| match &app.mode {
            Mode::PathEdit(l) if i == app.active => line_edit(ui, l),
            _ => {
                let r = ui.add(Label::new(title).truncate().sense(Sense::CLICK));
                if r.on_hover_text("Click to edit (Alt+D)").clicked() {
                    *action = Some(Action::EditPath);
                }
            }
        });
    });
}

fn tab_bar(ui: &mut Ui, app: &App, i: usize, action: &mut Option<Action>) {
    if app.tabs[i].is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for (k, name) in app.tab_names(i).into_iter().enumerate() {
            let b = Button::selectable(k == app.tab[i], format!("{} {name}", k + 1));
            let r = ui
                .add(b.sense(Sense::CLICK))
                .on_hover_text("Right click closes");
            if r.clicked() {
                *action = Some(Action::Tab(k));
            } else if r.secondary_clicked() {
                *action = Some(Action::CloseTab(k));
            }
        }
    });
}

/// Column titles; the name column has two: Name and Ext (the extension stays part of the name).
fn header_cols(mut h: egui_extras::TableRow, sort: (SortKey, bool), action: &mut Option<Action>) {
    h.col(|ui| {
        cell(ui, false, |ui| {
            sort_title(ui, "Name", SortKey::Name, sort, action);
            // Ext in the middle of the space left between Name and the Size column
            let mid = Layout::left_to_right(Align::Center).with_main_align(Align::Center);
            ui.with_layout(mid, |ui| sort_title(ui, "Ext", SortKey::Ext, sort, action));
        });
    });
    for (label, key) in [("Size", SortKey::Size), ("Date", SortKey::Date)] {
        h.col(|ui| cell(ui, false, |ui| sort_title(ui, label, key, sort, action)));
    }
}

fn sort_title(
    ui: &mut Ui,
    label: &str,
    key: SortKey,
    sort: (SortKey, bool),
    action: &mut Option<Action>,
) {
    let label = match sort {
        (k, false) if k == key => format!("{label} ⏶"),
        (k, true) if k == key => format!("{label} ⏷"),
        _ => label.to_owned(),
    };
    let l = Label::new(RichText::new(label).strong()).sense(Sense::CLICK);
    if ui.add(l).clicked() {
        *action = Some(Action::Sort(key));
    }
}

fn entry_color(panel: &Panel, e: &tc_core::panel::Entry) -> Color32 {
    if panel.is_selected(e) {
        MARK
    } else if e.ignored {
        MUTED
    } else if e.is_symlink {
        LINK
    } else if panel.browses_archive(e) {
        ARCHIVE
    } else if e.is_dir {
        Color32::WHITE
    } else {
        TEXT
    }
}

/// `cursor`: the active panel's cursor row, the only highlighted one.
fn entry_row(
    mut row: egui_extras::TableRow,
    (is_dir, color, [name, size, date]): (bool, Color32, [String; 3]),
    cursor: bool,
    mods: KeyModifiers,
    action: &mut Option<Action>,
) {
    let idx = row.index();
    if cursor {
        row.set_selected(true);
    }
    let name = RichText::new(name).color(color);
    row.col(|ui| {
        cell(ui, false, |ui| {
            ui.add(Label::new(if is_dir { name.strong() } else { name }).truncate())
        });
    });
    row.col(|ui| {
        cell(ui, true, |ui| ui.label(RichText::new(size).color(color)));
    });
    row.col(|ui| {
        cell(ui, false, |ui| ui.label(RichText::new(date).color(MUTED)));
    });
    let r = row.response();
    if r.drag_started() {
        *action = Some(Action::DragStart(idx));
    } else if r.double_clicked() {
        *action = Some(Action::Click(idx, KeyModifiers::NONE, true));
    } else if r.clicked() {
        *action = Some(Action::Click(idx, mods, false));
    } else if r.middle_clicked() {
        *action = Some(Action::NewTab(idx));
    } else if r.secondary_clicked() {
        // the menu acts on the clicked entry (or the selection)
        *action = Some(Action::Click(idx, KeyModifiers::NONE, false));
    }
    r.context_menu(|ui| entry_menu(ui, action));
}

/// Right-click menu: each item runs its key.
fn entry_menu(ui: &mut Ui, action: &mut Option<Action>) {
    for (label, code, mods) in ENTRY_MENU {
        if ui.button(RichText::new(label).monospace()).clicked() {
            *action = Some(Action::Key(code, mods));
            ui.close();
        }
    }
}

/// Shift / Ctrl (Cmd on macOS) held during a click.
fn click_mods(m: egui::Modifiers) -> KeyModifiers {
    let mut out = KeyModifiers::NONE;
    if m.shift {
        out |= KeyModifiers::SHIFT;
    }
    if m.command {
        out |= KeyModifiers::CONTROL;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_color_yields_to_selection_ignore_and_symlink() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.zip"), b"").unwrap();
        std::fs::write(tmp.path().join("a.txt"), b"").unwrap();
        std::fs::create_dir(tmp.path().join("d.zip")).unwrap();
        let mut p = Panel::open(tmp.path()).unwrap();
        let get =
            |p: &Panel, name: &str| p.entries().iter().find(|e| e.name == name).unwrap().clone();
        let zip = get(&p, "a.zip");
        assert_eq!(entry_color(&p, &zip), ARCHIVE);
        assert_eq!(entry_color(&p, &get(&p, "a.txt")), TEXT);
        assert_eq!(entry_color(&p, &get(&p, "d.zip")), Color32::WHITE);

        let mut ignored = zip.clone();
        ignored.ignored = true;
        assert_eq!(entry_color(&p, &ignored), MUTED);
        let mut symlink = zip.clone();
        symlink.is_symlink = true;
        assert_eq!(entry_color(&p, &symlink), LINK);

        let idx = p.entries().iter().position(|e| e.name == "a.zip").unwrap();
        p.set_cursor(idx);
        p.toggle_select();
        assert_eq!(entry_color(&p, &get(&p, "a.zip")), MARK);
    }

    #[test]
    fn new_browsable_archive_suffixes_are_colored_green() {
        let tmp = tempfile::tempdir().unwrap();
        let names = [
            "a.rar",
            "b.7z",
            "c.cab",
            "d.deb",
            "e.rpm",
            "f.jar",
            "g.apk",
            "h.zst",
            "i.tar.zst",
            "i.tzst",
            "j.lz4",
            "k.br",
            "l.docx",
            "m.xlsx",
            "n.pptx",
            "o.odt",
            "p.ods",
            "q.odp",
        ];
        for n in names {
            std::fs::write(tmp.path().join(n), b"").unwrap();
        }
        let p = Panel::open(tmp.path()).unwrap();
        for n in names {
            let e = p.entries().iter().find(|e| e.name == n).unwrap();
            assert_eq!(entry_color(&p, e), ARCHIVE, "{n}");
        }
    }
}
