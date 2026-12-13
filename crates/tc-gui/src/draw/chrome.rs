use super::widgets::line_edit;
use super::{MUTED, SYNC_LEFT, SYNC_RIGHT, icons, mono};

use eframe::egui::{self, Button, Id, RichText, ScrollArea, Sense, Ui};
use tc_gui::app::{App, MENUS, Mode, TOOLBAR, ToolItem};
use tc_gui::{KeyCode, KeyEvent, KeyModifiers};
/// Top menu bar (F9 or click); the open group drops down below its title.
/// True after a click beside the open menu: the caller closes it once the rest is drawn.
pub(super) fn menu_bar(ui: &mut Ui, app: &mut App) -> bool {
    let open = if let Mode::Menu(g, _) = app.mode {
        Some(g)
    } else {
        None
    };
    let mut run = None;
    let (mut outside, mut on_title) = (false, false);
    ui.horizontal(|ui| {
        for (g, (title, items)) in MENUS.iter().enumerate() {
            // not focusable: Tab stays with the app instead of walking into the menu
            let r = ui.add(Button::selectable(open == Some(g), *title).sense(Sense::CLICK));
            if r.clicked() {
                on_title = true;
                app.mode = if open == Some(g) {
                    Mode::Normal
                } else {
                    Mode::Menu(g, 0)
                };
            }
            if open != Some(g) {
                continue;
            }
            let sel = if let Mode::Menu(_, s) = app.mode {
                s
            } else {
                0
            };
            let (clicked, beside) = menu_drop(ui, r.rect.left_bottom(), (g, sel), items);
            outside = beside;
            if let Some(i) = clicked {
                run = Some((g, i));
            }
        }
    });
    if let Some((g, i)) = run {
        app.menu_run(g, i);
    }
    outside && !on_title
}

/// Dropdown of one menu group; returns the clicked item and whether a click went beside it.
fn menu_drop(
    ui: &Ui,
    pos: egui::Pos2,
    (group, sel): (usize, usize),
    items: &[(&str, KeyCode, KeyModifiers)],
) -> (Option<usize>, bool) {
    let mut run = None;
    // down to the window's bottom edge, else egui pushes a long menu up over the titles
    let height = ui.ctx().content_rect().bottom() - pos.y - 16.0;
    let moved = selection_moved(ui.ctx(), (group, sel));
    let area = egui::Area::new(Id::unique("menu-drop"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(260.0);
                let scroll = ScrollArea::vertical()
                    .id_salt(group)
                    .max_height(height)
                    .min_scrolled_height(height);
                scroll.show(ui, |ui| run = menu_items(ui, items, sel, moved));
            });
        });
    (run, area.response.clicked_elsewhere())
}

/// True when the open menu or its selected row differs from the last frame's, also on opening:
/// only then the list scrolls to the row, so the wheel stays free.
fn selection_moved(ctx: &egui::Context, now: (usize, usize)) -> bool {
    let frame = ctx.cumulative_frame_nr();
    let last = ctx.data_mut(|d| {
        let id = Id::unique("menu-sel");
        let last = d.get_temp::<((usize, usize), u64)>(id);
        d.insert_temp(id, (now, frame));
        last
    });
    last.is_none_or(|(sel, f)| sel != now || f + 1 < frame)
}

/// Rows of the open dropdown; returns the clicked one.
fn menu_items(
    ui: &mut Ui,
    items: &[(&str, KeyCode, KeyModifiers)],
    sel: usize,
    moved: bool,
) -> Option<usize> {
    let mut run = None;
    for (i, (label, ..)) in items.iter().enumerate() {
        let (name, key) = label.split_once("  ").unwrap_or((label, ""));
        let b = Button::selectable(i == sel, name)
            .shortcut_text(key.trim())
            .sense(Sense::CLICK)
            .min_size(egui::vec2(ui.available_width(), 0.0));
        let r = ui.add(b);
        if i == sel && moved {
            r.scroll_to_me(None);
        }
        if r.clicked() {
            run = Some(i);
        }
    }
    run
}

/// Icon toolbar under the menu bar; clicks send the key the menu lists.
pub(super) fn toolbar(ui: &mut Ui, app: &mut App) {
    // toolbar keys only act on the panels; greyed out on sub-screens, dialogs and prompts
    let enabled = matches!(app.mode, Mode::Normal) && app.idle();
    ui.horizontal(|ui| {
        if !enabled {
            ui.disable();
        }
        for (g, group) in TOOLBAR.iter().enumerate() {
            if g > 0 {
                ui.separator();
            }
            toolbar_group(ui, app, group);
        }
    });
}

fn toolbar_group(ui: &mut Ui, app: &mut App, group: &[ToolItem]) {
    for &(icon, tip, code, mods) in group {
        let clicked = ui
            .add(Button::new(RichText::new(icon).font(icons())).sense(Sense::CLICK))
            .on_hover_text(tip)
            .clicked();
        if clicked && app.idle() {
            app.on_key(KeyEvent::new(code, mods));
        }
    }
}

/// F-key bar; buttons are not focusable, so Tab and Space stay with the app.
/// Holding Shift shows the Shift alternates; the tooltip is the key's F1 help.
pub(super) fn footer(ui: &mut Ui, app: &mut App) {
    let shift = ui.input(|i| i.modifiers.shift);
    let help = app.help_text().1;
    ui.horizontal(|ui| {
        for &item in app.footer_keys() {
            let (label, code, mods) = if shift {
                app.footer_shifted(item)
            } else {
                item
            };
            let text = match (&app.mode, code) {
                (Mode::Sync(_), KeyCode::F(5)) => RichText::new(label).color(SYNC_LEFT),
                (Mode::Sync(_), KeyCode::F(6)) => RichText::new(label).color(SYNC_RIGHT),
                _ => RichText::new(label),
            };
            let tip = tc_gui::fmt::key_help(help, label);
            let clicked = ui
                .add_enabled(
                    app.footer_enabled(code, mods),
                    Button::new(text).sense(Sense::CLICK),
                )
                .on_hover_text(&tip)
                .on_disabled_hover_text(&tip)
                .clicked();
            if clicked && app.footer_active() {
                app.on_key(KeyEvent::new(code, mods));
            }
        }
    });
}

/// Prompt and command being typed; only shown in command mode (`:`).
pub(super) fn cmdline(ui: &mut Ui, app: &mut App) {
    ui.horizontal(|ui| {
        let prompt = format!("{}> ", app.panels[app.active].path().display());
        ui.label(RichText::new(prompt).font(mono()).color(MUTED));
        if let Mode::Cmd(l) = &app.mode {
            line_edit(ui, l);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let r = ui.add(Button::new("Terminal").sense(Sense::CLICK));
            if r.on_hover_text("Ctrl+O: open a terminal in this directory")
                .clicked()
            {
                app.on_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
            }
        });
    });
}
