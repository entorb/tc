use super::help::show_help;
use super::widgets::{line_edit, list_button, text_box};
use super::{ACCENT, MUTED, TEXT, icons, modal, mono};
use eframe::egui::{
    self, Align, Button, Color32, ComboBox, Context, Label, Layout, ModalResponse, Response,
    RichText, ScrollArea, Sense, Sides, Ui, vec2,
};
use tc_gui::app::{
    AgeKeyClick, AgeKeyForm, App, BmClick, BookmarkForm, BookmarkRow, ConnForm, FilterForm,
    FormRow, Mode, PackClick, PackForm, PasswordClick, PasswordForm, PropsForm, SettingsForm,
    VERSION,
};
use tc_gui::fmt::{self, Dialog, dialog, input_dialog, ncdu_progress};
use tc_gui::fmt::{ProcInfo, top_confirm, top_info};
use tc_gui::{KeyCode, KeyEvent, KeyModifiers};

/// What a mouse did in a form; applied through the app like the matching keys.
pub(super) enum FormAct {
    /// Row clicked: focus it, toggle a checkbox.
    Row(usize),
    /// Choice row, option picked in its dropdown.
    Choose(usize, usize),
    /// OK / Cancel button: Enter / Esc.
    Key(KeyCode),
    /// List row clicked: move the selection by this many rows, Enter when double-clicked.
    Pick(isize, bool),
    /// Bookmarks edit page.
    Bookmark(BmClick),
    /// Multi-rename tab title clicked.
    Tab(usize),
    /// Multi-rename placeholder button clicked: inserted into the focused field.
    Insert(&'static str),
    /// Multi-rename Editor text changed.
    Editor,
    /// Pack dialog click.
    Pack(PackClick),
    /// Age identity prompt click.
    AgeKey(AgeKeyClick),
    /// Password prompt click.
    Password(PasswordClick),
}
pub(super) fn overlays(ctx: &Context, app: &mut App, footer_top: f32) {
    let mut pressed = None;
    if let Some(d) = dialog(app) {
        // a stray click must not cancel a running copy or connect: only the close button does
        let busy = matches!(
            app.mode,
            Mode::Work(_) | Mode::Xfer(_) | Mode::Connecting(_)
        );
        pressed = show_dialog(ctx, ("dialog", busy), &d);
    }
    let act = match (&app.search_form, &app.mode) {
        (Some(form), _) => show_form(
            ctx,
            ("search", "Search"),
            (&form.rows, form.focus, form.error.as_deref()),
            Some("OK"),
        ),
        (None, Mode::Settings(form)) => show_settings(ctx, form),
        (None, Mode::Update { tag, check }) => show_update(ctx, tag, *check),
        (None, Mode::Props(form)) => show_props(ctx, form),
        (None, Mode::Pack(form)) => show_pack(ctx, form, footer_top),
        (None, Mode::AgeKey(form)) => show_age_key(ctx, form, footer_top),
        (None, Mode::Password(form)) => show_password(ctx, form, footer_top),
        (None, Mode::BookmarkEdit(form)) => show_bookmark_edit(ctx, form),
        (None, Mode::Filter(form)) => show_filter(ctx, form),
        (None, Mode::ConnEdit(form)) => show_conn_form(ctx, form),
        (None, Mode::Top(p)) => match (&p.draft, top_info(p)) {
            (Some(d), _) => show_form(
                ctx,
                ("proc-filter", "Process filter"),
                (&d.rows, d.focus, d.error.as_deref()),
                Some("OK"),
            ),
            (None, Some(info)) => show_info(ctx, &info),
            (None, None) => None,
        },
        (None, Mode::Ncdu(st)) => (st.draft.as_ref())
            .and_then(|d| show_ncdu_filter(ctx, (&d.rows, d.focus, d.error.as_deref()))),
        _ => None,
    };
    if let Mode::Sync(s) = &app.mode
        && let Some((_, text)) = &s.confirm
    {
        let d = Dialog::Text {
            title: "Sync Dirs",
            text: text.clone(),
        };
        pressed = pressed.or(show_dialog(ctx, ("sync-confirm", false), &d));
    }
    if let Mode::Ncdu(st) = &app.mode
        && let Some(text) = &st.confirm
    {
        let d = Dialog::Text {
            title: "Delete",
            text: text.clone(),
        };
        pressed = pressed.or(show_dialog(ctx, ("ncdu-confirm", false), &d));
    }
    if let Mode::Ncdu(st) = &app.mode
        && let Some(text) = ncdu_progress(st)
    {
        let d = Dialog::Text {
            title: "Scanning",
            text,
        };
        pressed = pressed.or(show_dialog(ctx, ("ncdu-progress", true), &d));
    }
    if let Mode::Top(p) = &app.mode
        && let Some((pid, name)) = &p.confirm
    {
        let d = Dialog::Text {
            title: "Kill",
            text: top_confirm(*pid, name),
        };
        pressed = pressed.or(show_dialog(ctx, ("top-confirm", false), &d));
    }
    if let Some(input) = &app.input {
        pressed = pressed.or(show_dialog(ctx, ("input", false), &input_dialog(input)));
    }
    if app.help {
        show_help(ctx, app);
    }
    apply(app, act.or(pressed));
}

/// Runs what the mouse did through the app, like the matching keys.
pub(super) fn apply(app: &mut App, act: Option<FormAct>) {
    match act {
        Some(FormAct::Row(i)) => app.form_click(i),
        Some(FormAct::Choose(i, k)) => app.form_choose(i, k),
        Some(FormAct::Key(c)) => app.on_key(KeyEvent::new(c, KeyModifiers::NONE)),
        Some(FormAct::Bookmark(c)) => app.bookmark_click(c),
        Some(FormAct::Tab(t)) => app.tab_click(t),
        Some(FormAct::Insert(s)) => app.rename_insert(s),
        Some(FormAct::Editor) => app.rename_editor_changed(),
        Some(FormAct::Pack(c)) => app.pack_click(c),
        Some(FormAct::AgeKey(c)) => app.age_key_click(c),
        Some(FormAct::Password(c)) => app.password_click(c),
        Some(FormAct::Pick(by, double)) => {
            let key = if by < 0 { KeyCode::Up } else { KeyCode::Down };
            for _ in 0..by.unsigned_abs() {
                app.on_key(KeyEvent::new(key, KeyModifiers::NONE));
            }
            if double || app.list_click_opens() {
                app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            }
        }
        None => {}
    }
}

/// Dialog as egui widgets; returns the key of a clicked button or checkbox (the app owns the keys).
/// A click outside closes it (Esc) unless `busy`.
fn show_dialog(ctx: &Context, (id, busy): (&str, bool), d: &Dialog) -> Option<FormAct> {
    let r = modal(id).show(ctx, |ui| {
        // progress popups keep one width while paths change
        ui.set_min_width(if busy { 640.0 } else { 420.0 });
        ui.set_max_width(720.0);
        match d {
            Dialog::Text { title, text } => {
                let x = title_bar(ui, title);
                x.or(text_with_keys(ui, text).map(FormAct::Key))
            }
            Dialog::Edit {
                title,
                head,
                line,
                tail,
            } => {
                let x = title_bar(ui, title);
                if !head.is_empty() {
                    ui.label(head.as_str());
                }
                line_edit(ui, line);
                x.or(text_with_keys(ui, tail.trim_start()).map(FormAct::Key))
            }
            Dialog::List {
                title,
                rows,
                sel,
                empty,
                buttons,
            } => {
                let x = title_bar(ui, title);
                let act = x.or(list_rows(ui, rows, *sel));
                if rows.is_empty() {
                    ui.label(*empty);
                }
                act.or(list_buttons(ui, buttons))
            }
        }
    });
    if busy {
        return r.inner;
    }
    or_outside(r)
}

/// Close icon of every popup title bar; must exist in the icon font (test).
pub(super) const CLOSE_ICON: &str = "✖";

/// Heading with a close button at the right, then a separator; the button is Esc.
pub(super) fn title_bar(ui: &mut Ui, title: &str) -> Option<FormAct> {
    let (_, x) = Sides::new().show(
        ui,
        |ui| ui.heading(title),
        |ui| icon_button(ui, CLOSE_ICON, "Close (Esc)"),
    );
    ui.separator();
    x.then_some(FormAct::Key(KeyCode::Esc))
}

/// The popup's action, or Esc when the click went beside it.
fn or_outside(r: ModalResponse<Option<FormAct>>) -> Option<FormAct> {
    let outside = r
        .backdrop_response
        .clicked()
        .then_some(FormAct::Key(KeyCode::Esc));
    r.inner.or(outside)
}

/// Buttons under a list; the key of the clicked one.
/// One-glyph labels are icons (icon font), the tooltip names the key.
fn list_buttons(ui: &mut Ui, buttons: &[(&str, &str, KeyCode, bool)]) -> Option<FormAct> {
    if buttons.is_empty() {
        return None;
    }
    ui.separator();
    ui.horizontal(|ui| {
        let mut act = None;
        for &(label, tip, code, enabled) in buttons {
            let text = match label.chars().count() {
                1 => RichText::new(label).font(icons()),
                _ => RichText::new(label),
            };
            let b = Button::new(text).sense(Sense::CLICK);
            if ui
                .add_enabled(enabled, b)
                .on_hover_text(tip)
                .on_disabled_hover_text(tip)
                .clicked()
            {
                act = Some(FormAct::Key(code));
            }
        }
        act
    })
    .inner
}

fn list_rows(ui: &mut Ui, rows: &[String], sel: usize) -> Option<FormAct> {
    let mut act = None;
    // scroll to the selection only when it moved: every frame never settles on fractional DPI (flicker, CPU)
    let id = ui.scope_id().with("list-sel");
    let follow = ui.data(|d| d.get_temp::<(usize, usize)>(id)) != Some((sel, rows.len()));
    ui.data_mut(|d| d.insert_temp(id, (sel, rows.len())));
    ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
        for (k, p) in rows.iter().enumerate() {
            let r = list_button(ui, p.as_str(), k == sel, false);
            if k == sel && follow {
                r.scroll_to_me(None);
            }
            if r.clicked() || r.double_clicked() {
                act = Some(FormAct::Pick(k as isize - sel as isize, r.double_clicked()));
            }
        }
    });
    act
}

/// `[k] Label` as a key of the app; None when `k` is no key name.
fn hint_key(k: &str) -> Option<KeyCode> {
    match k {
        "Enter" => Some(KeyCode::Enter),
        "Esc" => Some(KeyCode::Esc),
        "Space" => Some(KeyCode::Char(' ')),
        // `o/Enter`: alternatives of one action, the first is clicked
        _ if k.contains('/') => k.split('/').next().and_then(hint_key),
        _ => {
            let mut c = k.chars();
            c.next().filter(|_| c.next().is_none()).map(KeyCode::Char)
        }
    }
}

/// One line of `[key] Label` hints split on 3 spaces; None when any part is not a hint.
fn hint_line(line: &str) -> Option<Vec<(&str, &str, KeyCode)>> {
    line.split("   ")
        .map(|p| {
            let (k, label) = p.strip_prefix('[')?.split_once("] ")?;
            Some((k, label, hint_key(k)?))
        })
        .collect()
}

/// Text lines, then the trailing `[key] Label` hint lines as buttons (key shown as shortcut) and
/// `[x] / [ ]` lines as checkboxes. "any key" becomes an OK button. Returns the key clicked.
fn text_with_keys(ui: &mut Ui, text: &str) -> Option<KeyCode> {
    let lines: Vec<&str> = text.lines().collect();
    let mut body = lines.len();
    while body > 0 && (hint_line(lines[body - 1]).is_some() || lines[body - 1] == "any key") {
        body -= 1;
    }
    let mut pressed = None;
    for line in &lines[..body] {
        if let Some((on, label)) = line
            .strip_prefix("[x] ")
            .map(|l| (true, l))
            .or_else(|| line.strip_prefix("[ ] ").map(|l| (false, l)))
        {
            let mut on = on; // a copy: the app toggles the real one on Space
            let r = ui.checkbox(&mut on, label);
            unfocus(&r);
            if r.clicked() {
                pressed = Some(KeyCode::Char(' '));
            }
        } else {
            ui.label(*line);
        }
    }
    if lines[body..] == ["any key"] {
        // a lone close button sits bottom right
        let ok = ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            let b = Button::new("OK")
                .shortcut_text("Esc")
                .min_size(vec2(110.0, 0.0));
            ui.add(b.sense(Sense::CLICK)).clicked()
        });
        return pressed.or(ok.inner.then_some(KeyCode::Esc));
    }
    // a grid: several hint lines line up in columns (conflict dialog)
    egui::Grid::new(ui.scope_id().with("hints")).show(ui, |ui| {
        for line in &lines[body..] {
            let hints = hint_line(line).unwrap_or_else(|| vec![("Esc", "OK", KeyCode::Esc)]);
            for (k, label, code) in hints {
                let b = Button::new(label)
                    .shortcut_text(k)
                    .min_size(vec2(110.0, 0.0))
                    .sense(Sense::CLICK);
                if ui.add(b).clicked() {
                    pressed = Some(code);
                }
            }
            ui.end_row();
        }
    });
    pressed
}

fn show_settings(ctx: &Context, form: &SettingsForm) -> Option<FormAct> {
    show_form(
        ctx,
        ("settings", "Settings"),
        (&form.rows, form.focus, form.note.as_deref()),
        None,
    )
}

/// Modal form: (id, title), (rows, focus, error), then OK / Cancel (none when `ok` is None).
fn show_form(
    ctx: &Context,
    (id, title): (&str, &str),
    (rows, focus, error): (&[FormRow], usize, Option<&str>),
    ok: Option<&str>,
) -> Option<FormAct> {
    or_outside(modal(id).show(ctx, |ui| {
        ui.set_width(560.0);
        let x = title_bar(ui, title);
        let act = x.or(form_rows(ui, rows, focus, error));
        act.or(ok.and_then(|ok| ok_cancel(ui, ok)))
    }))
}

/// Process info: label / value grid; a click outside closes it (as Esc).
fn show_info(ctx: &Context, info: &ProcInfo) -> Option<FormAct> {
    let r = modal("proc-info").show(ctx, |ui| {
        ui.set_min_width(480.0);
        let x = title_bar(ui, info.title.trim());
        egui::Grid::new("proc-info-grid")
            .num_columns(2)
            .spacing(vec2(16.0, 6.0))
            .show(ui, |ui| {
                for (label, value) in &info.rows {
                    ui.label(RichText::new(*label).color(MUTED));
                    ui.add(Label::new(value.as_str()).wrap());
                    ui.end_row();
                }
            });
        x
    });
    or_outside(r)
}

/// New release: checkbox and two buttons, no key hints (Enter, Space and Esc still work).
fn show_update(ctx: &Context, tag: &str, check: bool) -> Option<FormAct> {
    let r = modal("update").show(ctx, |ui| {
        ui.set_width(360.0);
        let mut act = title_bar(ui, "Update available");
        ui.label(RichText::new(format!("tc {tag} is ready to download.")).strong());
        let running = format!("You have {}.", VERSION.unwrap_or("?"));
        ui.label(RichText::new(running).color(MUTED));
        ui.add_space(8.0);
        let mut on = check; // a copy: the app toggles the real one
        let r = ui.checkbox(&mut on, "Check for updates daily");
        unfocus(&r);
        if r.clicked() {
            act = Some(FormAct::Key(KeyCode::Char(' ')));
        }
        ui.add_space(8.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let fill = ui.visuals().selection.bg_fill;
            let open = Button::new("Open release page").fill(fill);
            if ui.add(open.sense(Sense::CLICK)).clicked() {
                act = Some(FormAct::Key(KeyCode::Enter));
            }
            if ui.add(Button::new("Later").sense(Sense::CLICK)).clicked() {
                act = Some(FormAct::Key(KeyCode::Esc));
            }
        });
        act
    });
    or_outside(r)
}

/// Icon buttons of the bookmark list and edit page; must exist in the icon font (test).
pub(super) const BM_ICONS: [&str; 4] = ["✚", "➖", "⏶", "⏷"];

fn icon_button(ui: &mut Ui, icon: &str, tip: &str) -> bool {
    ui.add(Button::new(RichText::new(icon).font(icons())).sense(Sense::CLICK))
        .on_hover_text(tip)
        .clicked()
}

/// All bookmarks as rows: order buttons, alias, path, delete; Add, Save, Cancel below.
fn show_bookmark_edit(ctx: &Context, form: &BookmarkForm) -> Option<FormAct> {
    let r = modal("bookmark-edit").show(ctx, |ui| {
        ui.set_width(860.0);
        let mut act = title_bar(ui, "Edit bookmarks").map(|_| BmClick::Cancel);
        ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
            egui::Grid::new("bookmark-edit-grid")
                .num_columns(5)
                .spacing(vec2(8.0, 6.0))
                .show(ui, |ui| {
                    ui.label("");
                    ui.label("");
                    ui.label(RichText::new("Alias").strong().color(MUTED));
                    ui.label(RichText::new("Path").strong().color(MUTED));
                    ui.end_row();
                    for (i, row) in form.rows.iter().enumerate() {
                        if let Some(c) = bookmark_row(ui, i, row, form.focus) {
                            act = Some(c);
                        }
                        ui.end_row();
                    }
                });
        });
        if form.rows.is_empty() {
            ui.label(RichText::new("(no bookmarks, ✚ adds the current directory)").color(MUTED));
        }
        if let Some(e) = &form.error {
            ui.label(RichText::new(e).color(Color32::LIGHT_RED));
        }
        ui.separator();
        ui.horizontal(|ui| {
            if icon_button(ui, BM_ICONS[0], "Add the current directory (Insert)") {
                act = Some(BmClick::Add);
            }
            if ui.add(Button::new("Save").sense(Sense::CLICK)).clicked() {
                act = Some(BmClick::Save);
            }
            if ui.add(Button::new("Cancel").sense(Sense::CLICK)).clicked() {
                act = Some(BmClick::Cancel);
            }
        });
        act.map(FormAct::Bookmark)
    });
    or_outside(r)
}

/// One edit row: up / down, alias and path fields, delete.
fn bookmark_row(
    ui: &mut Ui,
    i: usize,
    row: &BookmarkRow,
    focus: (usize, usize),
) -> Option<BmClick> {
    let mut act = None;
    ui.horizontal(|ui| {
        if icon_button(ui, BM_ICONS[2], "Move up (Ctrl+Up)") {
            act = Some(BmClick::Up(i));
        }
        if icon_button(ui, BM_ICONS[3], "Move down (Ctrl+Down)") {
            act = Some(BmClick::Down(i));
        }
    });
    ui.label(RichText::new(format!("{}", i + 1)).color(MUTED));
    for (c, (l, w)) in [(&row.alias, 200.0), (&row.path, 480.0)]
        .into_iter()
        .enumerate()
    {
        let r = ui.allocate_ui(vec2(w, ui.spacing().interact_size.y), |ui| {
            ui.set_width(w);
            text_box(ui, l, focus == (i, c))
        });
        if r.inner.clicked() {
            act = Some(BmClick::Field(i, c));
        }
    }
    if icon_button(ui, BM_ICONS[1], "Delete this bookmark (F8)") {
        act = Some(BmClick::Delete(i));
    }
    act
}

/// OK / Cancel buttons; not focusable, so Tab, Space and Enter stay with the app.
fn ok_cancel(ui: &mut Ui, ok: &str) -> Option<FormAct> {
    ui.separator();
    ok_cancel_buttons(ui, ok)
}

fn ok_cancel_buttons(ui: &mut Ui, ok: &str) -> Option<FormAct> {
    ui.horizontal(|ui| {
        let button = |ui: &mut Ui, t: &str| ui.add(Button::new(t).sense(Sense::CLICK)).clicked();
        if button(ui, ok) {
            Some(FormAct::Key(KeyCode::Enter))
        } else if button(ui, "Cancel") {
            Some(FormAct::Key(KeyCode::Esc))
        } else {
            None
        }
    })
    .inner
}

/// Connection form: the fields of the selected type, then what Enter saves and the error.
fn show_conn_form(ctx: &Context, form: &ConnForm) -> Option<FormAct> {
    or_outside(modal("conn-form").show(ctx, |ui| {
        ui.set_width(560.0);
        let x = title_bar(ui, "Connection");
        let shown = (0..form.rows.len()).filter(|&i| !form.hidden(i));
        let mut act = x.or(field_grid(ui, "conn-form", &form.rows, shown, form.focus));
        if form.scheme().is_container() && ui.button("Pick a running container (F2)").clicked() {
            act = Some(FormAct::Key(KeyCode::F(2)));
        }
        ui.add_space(4.0);
        ui.label(RichText::new(form.hint()).color(MUTED));
        if let Some(e) = &form.error {
            ui.label(RichText::new(e).color(Color32::LIGHT_RED));
        }
        act.or(ok_cancel(ui, "Save"))
    }))
}

/// Multi-rename over the whole window: form, then as many old -> new rows as fit; keys go through the app.
/// Panel filter: text fields, then the file types of the directory as checkboxes, OK / Cancel.
fn show_filter(ctx: &Context, form: &FilterForm) -> Option<FormAct> {
    or_outside(modal("panel-filter").show(ctx, |ui| {
        ui.set_width(560.0);
        let x = title_bar(ui, "Filter");
        let act = x.or(form_rows(ui, &form.rows, form.focus, form.error.as_deref()));
        ui.separator();
        ui.label(RichText::new("File types (none checked: all)").strong());
        let types = ScrollArea::vertical()
            .max_height(220.0)
            .show(ui, |ui| filter_types(ui, form))
            .inner;
        act.or(types).or(ok_cancel(ui, "OK"))
    }))
}

/// File type checkboxes, wrapped; a click reports its form row (after the text rows).
fn filter_types(ui: &mut Ui, form: &FilterForm) -> Option<FormAct> {
    let first = form.rows.len();
    ui.horizontal_wrapped(|ui| {
        let mut act = None;
        for (k, (ext, n, on)) in form.exts.iter().enumerate() {
            let name = if ext.is_empty() {
                "(none)".to_owned()
            } else {
                format!(".{ext}")
            };
            let color = if form.focus == first + k {
                ACCENT
            } else {
                TEXT
            };
            let mut on = *on; // a copy: the app toggles the real one on the click
            let r = ui.checkbox(&mut on, RichText::new(format!("{name} ({n})")).color(color));
            unfocus(&r);
            if r.clicked() {
                act = Some(FormAct::Row(first + k));
            }
        }
        act
    })
    .inner
}

/// Dir Size scan filter: the fields, what they take, OK / Cancel.
fn show_ncdu_filter(
    ctx: &Context,
    (rows, focus, error): (&[FormRow], usize, Option<&str>),
) -> Option<FormAct> {
    or_outside(modal("ncdu-filter").show(ctx, |ui| {
        ui.set_width(560.0);
        let x = title_bar(ui, "Scan filter");
        let act = x.or(form_rows(ui, rows, focus, error));
        ui.add_space(4.0);
        ui.label(RichText::new(fmt::NCDU_FILTER_INFO).color(MUTED));
        act.or(ok_cancel(ui, "Rescan"))
    }))
}

/// Properties: the fields, then the mode preview and file info, OK / Cancel.
fn show_props(ctx: &Context, form: &PropsForm) -> Option<FormAct> {
    let lines = form.lines().join("\n");
    or_outside(modal("props").show(ctx, |ui| {
        ui.set_width(560.0);
        let x = title_bar(ui, "Properties");
        let act = x.or(form_rows(ui, &form.rows, form.focus, form.error.as_deref()));
        ui.separator();
        ui.label(RichText::new(lines).monospace());
        act.or(ok_cancel(ui, "Apply"))
    }))
}

/// Fixed width of Pack dialog text and dropdown cells (also across suffix changes).
const PACK_FIELD_W: f32 = 420.0;

fn show_pack(ctx: &Context, form: &PackForm, footer_top: f32) -> Option<FormAct> {
    modal_above_footer(ctx, "pack", footer_top, |ui| {
        ui.set_width(560.0);
        let x = title_bar(ui, "Pack");
        ui.label(RichText::new(format!("Pack {} item(s)", form.item_count())).color(MUTED));
        let fields = pack_fields(ui, form);
        let error = pack_error(ui, form.error.as_deref());
        let buttons = pack_ok_cancel(ui);
        x.or(fields).or(error).or(buttons)
    })
}

/// `Modal` layout without covering the footer: `Modal`'s full-viewport backdrop sits in
/// `Order::Foreground` over the F-key footer and eats its clicks (`footer_active`), while a
/// backdrop-less `Area` lets outside clicks act on panels below. One `Area` keeps the dialog
/// `area_rect` dialog-sized and above its own backdrop; backdrop clicks send Esc (`or_outside`).
fn modal_above_footer(
    ctx: &Context,
    id: &str,
    footer_top: f32,
    add: impl FnOnce(&mut Ui) -> Option<FormAct>,
) -> Option<FormAct> {
    let out = egui::Area::new(egui::Id::unique(id))
        .kind(egui::UiKind::Modal)
        .sense(Sense::hover())
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .order(egui::Order::Foreground)
        .interactable(true)
        .fade_in(false)
        .show(ctx, |ui| {
            let full = ctx.content_rect();
            let bg_rect = egui::Rect::from_min_max(
                full.min,
                egui::pos2(full.max.x, footer_top.clamp(full.min.y, full.max.y)),
            );
            let mut backdrop = ui.new_child(
                egui::UiBuilder::new()
                    .sense(Sense::CLICK | Sense::DRAG)
                    .max_rect(bg_rect),
            );
            backdrop.set_min_size(bg_rect.size());
            ui.painter()
                .rect_filled(bg_rect, 0.0, Color32::from_black_alpha(100));
            let backdrop_response = backdrop.response();
            let inner = ui
                .scope_builder(
                    egui::UiBuilder::new().sense(Sense::CLICK | Sense::DRAG),
                    |ui| egui::Frame::popup(ui.style()).show(ui, add).inner,
                )
                .inner;
            (inner, backdrop_response.clicked())
        });
    let (inner, outside) = out.inner;
    inner.or(outside.then_some(FormAct::Key(KeyCode::Esc)))
}

fn pack_error(ui: &mut Ui, error: Option<&str>) -> Option<FormAct> {
    if let Some(e) = error {
        ui.label(RichText::new(e).color(Color32::LIGHT_RED));
    }
    None
}

fn pack_ok_cancel(ui: &mut Ui) -> Option<FormAct> {
    ui.separator();
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if pack_button(ui, "Pack") {
            Some(FormAct::Key(KeyCode::Enter))
        } else if pack_button(ui, "Cancel") {
            Some(FormAct::Key(KeyCode::Esc))
        } else {
            None
        }
    })
    .inner
}

fn pack_button(ui: &mut Ui, label: &str) -> bool {
    ui.add(Button::new(label).sense(Sense::CLICK)).clicked()
}

fn pack_fields(ui: &mut Ui, form: &PackForm) -> Option<FormAct> {
    egui::Grid::new("pack-fields")
        .num_columns(2)
        .spacing(vec2(12.0, 6.0))
        .show(ui, |ui| {
            let mut a = pack_name_row(ui, form);
            ui.end_row();
            a = a.or(pack_type_row(ui, form));
            ui.end_row();
            a = a.or(pack_folder_row(ui, form));
            ui.end_row();
            if form.level_labels().is_some() {
                a = a.or(pack_level_row(ui, form));
                ui.end_row();
            }
            a = a.or(pack_password_check_row(ui, form));
            ui.end_row();
            if form.password {
                a = a.or(pack_password_text_row(ui, form));
                ui.end_row();
            }
            a = a.or(pack_age_row(ui, form));
            ui.end_row();
            if form.age {
                a = a.or(pack_pub_key_row(ui, form));
                ui.end_row();
            }
            a
        })
        .inner
}

fn pack_label(ui: &mut Ui, text: &str, focused: bool) -> bool {
    let color = if focused { ACCENT } else { TEXT };
    ui.add(Label::new(RichText::new(text).color(color).strong()).sense(Sense::click()))
        .clicked()
}

fn pack_name_row(ui: &mut Ui, form: &PackForm) -> Option<FormAct> {
    let hit = pack_label(ui, "File name", form.focus == 0);
    let suffix_w = ui
        .painter()
        .layout_no_wrap(form.suffix().to_owned(), mono(), MUTED)
        .size()
        .x;
    let item_w = (PACK_FIELD_W - suffix_w - ui.spacing().item_spacing.x).max(100.0);
    let h = ui.spacing().interact_size.y;
    let r = ui
        .allocate_ui(vec2(PACK_FIELD_W, h), |ui| {
            ui.set_width(PACK_FIELD_W);
            ui.horizontal(|ui| pack_name_input(ui, form, item_w, h))
        })
        .inner
        .inner;
    if hit || r.clicked() {
        Some(FormAct::Pack(PackClick::Focus(0)))
    } else {
        None
    }
}

fn pack_name_input(ui: &mut Ui, form: &PackForm, item_w: f32, h: f32) -> Response {
    let r = ui
        .allocate_ui(vec2(item_w, h), |ui| {
            ui.set_width(item_w);
            text_box(ui, &form.name, form.focus == 0)
        })
        .inner;
    ui.label(RichText::new(form.suffix()).color(MUTED));
    r
}

fn pack_folder_row(ui: &mut Ui, form: &PackForm) -> Option<FormAct> {
    let hit = pack_label(ui, "Folder", form.focus == 2);
    let h = ui.spacing().interact_size.y;
    let r = ui
        .allocate_ui(vec2(PACK_FIELD_W, h), |ui| {
            ui.set_width(PACK_FIELD_W);
            text_box(ui, &form.folder, form.focus == 2)
        })
        .inner;
    if hit || r.clicked() {
        Some(FormAct::Pack(PackClick::Focus(2)))
    } else {
        None
    }
}

fn pack_type_row(ui: &mut Ui, form: &PackForm) -> Option<FormAct> {
    let hit = pack_label(ui, "Type", form.focus == 1);
    let mut pick = form.type_idx;
    let labels = form.type_labels();
    let r =
        ComboBox::from_id_salt("pack-type").show_index(ui, &mut pick, labels.len(), |j| labels[j]);
    unfocus(&r);
    if r.changed() {
        Some(FormAct::Pack(PackClick::Type(pick)))
    } else if hit {
        Some(FormAct::Pack(PackClick::CycleType))
    } else {
        None
    }
}

fn pack_level_row(ui: &mut Ui, form: &PackForm) -> Option<FormAct> {
    let hit = pack_label(ui, "Compression", form.focus == 3);
    let Some(labels) = form.level_labels() else {
        return hit.then_some(FormAct::Pack(PackClick::CycleLevel));
    };
    let mut pick = form.level_idx;
    let r =
        ComboBox::from_id_salt("pack-level").show_index(ui, &mut pick, labels.len(), |j| labels[j]);
    unfocus(&r);
    if r.changed() {
        Some(FormAct::Pack(PackClick::Level(pick)))
    } else if hit {
        Some(FormAct::Pack(PackClick::CycleLevel))
    } else {
        None
    }
}

fn pack_password_check_row(ui: &mut Ui, form: &PackForm) -> Option<FormAct> {
    let hit = pack_label(ui, "Encrypt with password", form.focus == 4);
    let h = ui.spacing().interact_size.y;
    let mut on = form.password;
    let r = ui
        .allocate_ui(vec2(PACK_FIELD_W, h), |ui| {
            ui.set_width(PACK_FIELD_W);
            ui.checkbox(&mut on, "")
        })
        .inner;
    unfocus(&r);
    if r.changed() {
        Some(FormAct::Pack(PackClick::Password(on)))
    } else if hit {
        Some(FormAct::Pack(PackClick::TogglePassword))
    } else {
        None
    }
}

fn pack_password_text_row(ui: &mut Ui, form: &PackForm) -> Option<FormAct> {
    let hit = pack_label(ui, "Password", form.focus == 5);
    let masked = form.password_view();
    let h = ui.spacing().interact_size.y;
    // unfocused text_box with `secret`: stars only, keys stay with App::on_key
    let r = ui
        .allocate_ui(vec2(PACK_FIELD_W, h), |ui| {
            ui.set_width(PACK_FIELD_W);
            text_box(ui, &masked, false)
        })
        .inner;
    if hit || r.clicked() {
        Some(FormAct::Pack(PackClick::Focus(5)))
    } else {
        None
    }
}

fn pack_age_row(ui: &mut Ui, form: &PackForm) -> Option<FormAct> {
    let hit = pack_label(ui, "Encrypt with age", form.focus == 6);
    let h = ui.spacing().interact_size.y;
    let mut on = form.age;
    let r = ui
        .allocate_ui(vec2(PACK_FIELD_W, h), |ui| {
            ui.set_width(PACK_FIELD_W);
            ui.checkbox(&mut on, "")
        })
        .inner;
    unfocus(&r);
    if r.changed() {
        Some(FormAct::Pack(PackClick::Age(on)))
    } else if hit {
        Some(FormAct::Pack(PackClick::ToggleAge))
    } else {
        None
    }
}

fn pack_pub_key_row(ui: &mut Ui, form: &PackForm) -> Option<FormAct> {
    let hit = pack_label(ui, "Public key", form.focus == 7);
    let (act, r) = key_file_cell(ui, &form.pub_key, form.focus == 7, &form.pub_hist);
    match act {
        Some(KeyCellAct::Browse) => Some(FormAct::Pack(PackClick::BrowseKey)),
        Some(KeyCellAct::Pick(i)) => Some(FormAct::Pack(PackClick::PickPubHistory(i))),
        None if hit || r.clicked() => Some(FormAct::Pack(PackClick::Focus(7))),
        None => None,
    }
}

enum KeyCellAct {
    Browse,
    Pick(usize),
}

fn button_w(ui: &Ui, label: &str) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let text = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, TEXT)
        .size()
        .x;
    text + 2.0 * ui.spacing().button_padding.x + 2.0
}

/// Fixed PACK_FIELD_W cell: `[text_box][Browse (F2)][⏷]`; text box gets the remaining width.
fn key_file_cell(
    ui: &mut Ui,
    l: &tc_core::cmdline::LineEdit,
    focused: bool,
    hist: &[std::path::PathBuf],
) -> (Option<KeyCellAct>, Response) {
    let h = ui.spacing().interact_size.y;
    let gap = ui.spacing().item_spacing.x;
    let bw = button_w(ui, "Browse (F2)");
    let mw = button_w(ui, "⏷");
    let item_w = (PACK_FIELD_W - bw - mw - 2.0 * gap).max(60.0);
    let mut act = None;
    let r = ui
        .allocate_ui(vec2(PACK_FIELD_W, h), |ui| {
            ui.set_width(PACK_FIELD_W);
            ui.horizontal(|ui| {
                let r = ui
                    .allocate_ui(vec2(item_w, h), |ui| {
                        ui.set_width(item_w);
                        text_box(ui, l, focused)
                    })
                    .inner;
                let br = ui
                    .allocate_ui(vec2(bw, h), |ui| {
                        ui.set_width(bw);
                        pack_button(ui, "Browse (F2)")
                    })
                    .inner;
                if br {
                    act = Some(KeyCellAct::Browse);
                }
                ui.allocate_ui(vec2(mw, h), |ui| {
                    ui.set_width(mw);
                    key_hist_menu(ui, hist, &mut act);
                });
                r
            })
            .inner
        })
        .inner;
    (act, r)
}

fn key_hist_menu(ui: &mut Ui, hist: &[std::path::PathBuf], act: &mut Option<KeyCellAct>) {
    ui.menu_button("⏷", |ui| {
        if hist.is_empty() {
            ui.label(RichText::new("no earlier values").color(MUTED));
        } else {
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    for (i, v) in hist.iter().enumerate() {
                        if ui.button(v.to_string_lossy()).clicked() {
                            *act = Some(KeyCellAct::Pick(i));
                            ui.close();
                        }
                    }
                });
        }
    })
    .response
    .on_hover_text("Earlier values (Ctrl+Up/Down)");
}

fn show_age_key(ctx: &Context, form: &AgeKeyForm, footer_top: f32) -> Option<FormAct> {
    modal_above_footer(ctx, "age-key", footer_top, |ui| {
        ui.set_width(560.0);
        let x = title_bar(ui, "Decrypt age");
        ui.label(RichText::new(form.subtitle()).color(MUTED));
        let fields = age_key_fields(ui, form);
        let error = pack_error(ui, form.error.as_deref());
        let buttons = prompt_ok_cancel(ui, form.ok_label());
        x.or(fields).or(error).or(buttons)
    })
}

fn age_key_fields(ui: &mut Ui, form: &AgeKeyForm) -> Option<FormAct> {
    egui::Grid::new("age-key-fields")
        .num_columns(2)
        .spacing(vec2(12.0, 6.0))
        .show(ui, |ui| {
            let mut a = age_identity_row(ui, form);
            ui.end_row();
            if form.has_folder() {
                a = a.or(age_folder_row(ui, form));
                ui.end_row();
            }
            a
        })
        .inner
}

fn age_identity_row(ui: &mut Ui, form: &AgeKeyForm) -> Option<FormAct> {
    let hit = pack_label(ui, "Identity key", form.focus == 0);
    let (act, r) = key_file_cell(ui, &form.key, form.focus == 0, &form.key_hist);
    match act {
        Some(KeyCellAct::Browse) => Some(FormAct::AgeKey(AgeKeyClick::Browse)),
        Some(KeyCellAct::Pick(i)) => Some(FormAct::AgeKey(AgeKeyClick::PickKeyHistory(i))),
        None if hit || r.clicked() => Some(FormAct::AgeKey(AgeKeyClick::Focus(0))),
        None => None,
    }
}

fn age_folder_row(ui: &mut Ui, form: &AgeKeyForm) -> Option<FormAct> {
    let hit = pack_label(ui, "Folder", form.focus == 1);
    let h = ui.spacing().interact_size.y;
    let r = ui
        .allocate_ui(vec2(PACK_FIELD_W, h), |ui| {
            ui.set_width(PACK_FIELD_W);
            text_box(ui, &form.folder, form.focus == 1)
        })
        .inner;
    if hit || r.clicked() {
        Some(FormAct::AgeKey(AgeKeyClick::Focus(1)))
    } else {
        None
    }
}

fn prompt_ok_cancel(ui: &mut Ui, ok: &str) -> Option<FormAct> {
    ui.separator();
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if pack_button(ui, ok) {
            Some(FormAct::Key(KeyCode::Enter))
        } else if pack_button(ui, "Cancel") {
            Some(FormAct::Key(KeyCode::Esc))
        } else {
            None
        }
    })
    .inner
}

fn show_password(ctx: &Context, form: &PasswordForm, footer_top: f32) -> Option<FormAct> {
    modal_above_footer(ctx, "password", footer_top, |ui| {
        ui.set_width(560.0);
        let x = title_bar(ui, "Archive password");
        ui.label(RichText::new(form.subtitle()).color(MUTED));
        let fields = password_fields(ui, form);
        let error = pack_error(ui, form.error.as_deref());
        let buttons = prompt_ok_cancel(ui, form.ok_label());
        x.or(fields).or(error).or(buttons)
    })
}

fn password_fields(ui: &mut Ui, form: &PasswordForm) -> Option<FormAct> {
    egui::Grid::new("password-fields")
        .num_columns(2)
        .spacing(vec2(12.0, 6.0))
        .show(ui, |ui| {
            let mut a = password_row(ui, form);
            ui.end_row();
            if form.has_folder() {
                a = a.or(password_folder_row(ui, form));
                ui.end_row();
            }
            a
        })
        .inner
}

fn password_row(ui: &mut Ui, form: &PasswordForm) -> Option<FormAct> {
    let hit = pack_label(ui, "Password", form.focus == 0);
    let masked = form.password_view();
    let h = ui.spacing().interact_size.y;
    // unfocused text_box with `secret`: renders stars and caret, never takes keys or focus
    // away from App::on_key, so typed chars reach the real (hidden) password LineEdit.
    let r = ui
        .allocate_ui(vec2(PACK_FIELD_W, h), |ui| {
            ui.set_width(PACK_FIELD_W);
            text_box(ui, &masked, false)
        })
        .inner;
    if hit || r.clicked() {
        Some(FormAct::Password(PasswordClick::Focus(0)))
    } else {
        None
    }
}

fn password_folder_row(ui: &mut Ui, form: &PasswordForm) -> Option<FormAct> {
    let hit = pack_label(ui, "Folder", form.focus == 1);
    let h = ui.spacing().interact_size.y;
    let r = ui
        .allocate_ui(vec2(PACK_FIELD_W, h), |ui| {
            ui.set_width(PACK_FIELD_W);
            text_box(ui, &form.folder, form.focus == 1)
        })
        .inner;
    if hit || r.clicked() {
        Some(FormAct::Password(PasswordClick::Focus(1)))
    } else {
        None
    }
}

/// Form as a label | widget grid, the focused row's label highlighted, and the error under it.
/// Returns what the mouse did (a focused text field keeps its own clicks).
fn form_rows(ui: &mut Ui, rows: &[FormRow], focus: usize, error: Option<&str>) -> Option<FormAct> {
    let act = field_grid(ui, "form", rows, 0..rows.len(), focus);
    if let Some(e) = error {
        ui.label(RichText::new(e).color(Color32::LIGHT_RED));
    }
    act
}

/// Form rows `shown` (indexes into `rows`) as label | widget grid rows, `focus` highlighted.
pub(super) fn field_grid(
    ui: &mut Ui,
    id: &str,
    rows: &[FormRow],
    shown: impl Iterator<Item = usize>,
    focus: usize,
) -> Option<FormAct> {
    let mut act = None;
    egui::Grid::new(id)
        .num_columns(2)
        .spacing(vec2(12.0, 6.0))
        .show(ui, |ui| {
            for i in shown {
                let row = &rows[i];
                let label = fmt::rename_shown(row.label());
                if let Some(a) = form_row(ui, i, row, i == focus, label) {
                    act = Some(a);
                }
                ui.end_row();
            }
        });
    act
}

/// One grid row: a text field, checkbox or dropdown drawn by egui, its state owned by the app;
/// `shown` is the label text (the row's key is `row.label()`).
pub(super) fn form_row(
    ui: &mut Ui,
    i: usize,
    row: &FormRow,
    focused: bool,
    shown: &str,
) -> Option<FormAct> {
    let color = if focused { ACCENT } else { TEXT };
    let label = |t: &str| RichText::new(t.to_owned()).color(color);
    let click = |ui: &mut Ui, t: RichText| ui.add(Label::new(t).sense(Sense::click())).clicked();
    let hit = match row {
        FormRow::Text(name, l) => {
            let name_label = ui.add(Label::new(label(shown).strong()).sense(Sense::click()));
            let hit = with_tip(name_label, name).clicked();
            text_box(ui, l, focused).clicked() || hit
        }
        FormRow::Check(name, on) => {
            ui.label("");
            let mut on = *on; // a copy: the app toggles the real one on the click
            let r = with_tip(ui.checkbox(&mut on, label(shown)), name);
            unfocus(&r);
            r.clicked()
        }
        FormRow::Choice(name, opts, k) => {
            let hit = click(ui, label(shown).strong());
            let mut pick = *k;
            let r = ComboBox::from_id_salt(("form-choice", i)).show_index(
                ui,
                &mut pick,
                opts.len(),
                |j| opts[j],
            );
            let r = with_tip(r, name);
            unfocus(&r);
            if r.changed() || r.clicked() || hit {
                return Some(FormAct::Choose(i, pick));
            }
            false
        }
    };
    hit.then_some(FormAct::Row(i))
}

/// Hover text with an example for the multi-rename options (none for other forms).
fn with_tip(r: Response, label: &str) -> Response {
    match fmt::rename_tip(label) {
        Some(t) => r.on_hover_text(t),
        None => r,
    }
}

/// egui focuses clicked widgets and would then take Space / Enter too; the app owns the keys.
fn unfocus(r: &Response) {
    if r.has_focus() {
        r.surrender_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::{KeyCode, hint_line};

    #[test]
    fn hint_lines_split_into_keys() {
        let h = hint_line("[Enter] Open release page   [Space] Toggle   [Esc] Close").unwrap();
        assert_eq!(h.len(), 3);
        assert_eq!(h[1], ("Space", "Toggle", KeyCode::Char(' ')));
        assert_eq!(
            hint_line("[O] Overwrite all").unwrap()[0].2,
            KeyCode::Char('O')
        );
        assert!(hint_line("File exists").is_none());
        assert!(hint_line("[abc] no key").is_none());
    }
}
