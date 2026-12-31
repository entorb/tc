use super::{Look, Mode, draw, setup_fonts};
use crate::keys;
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, RawInput};
use tc_core::panel::Panel;
use tc_gui::app::{App, PackClick, PackForm};
use tc_gui::{KeyCode, KeyEvent, KeyModifiers};

const SCREEN: egui::Rect =
    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1000.0, 640.0));

fn frame(
    ctx: &egui::Context,
    app: &mut App,
    look: &mut Look,
    events: Vec<Event>,
) -> egui::FullOutput {
    let input = RawInput {
        events: events.clone(),
        screen_rect: Some(SCREEN),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        let field = super::field_active(ui.ctx());
        let alt = ui.input(|i| i.modifiers.alt && !i.modifiers.ctrl);
        for ev in &events {
            match keys::translate_for(ev, alt, field) {
                Some(keys::Input::Key(k)) => app.on_key(k),
                Some(keys::Input::Paste(t)) => app.on_paste(t),
                None => {}
            }
        }
        app.tick();
        draw(ui, app, look);
    });
    out.textures_delta.clear();
    out
}

fn press(k: Key, m: Modifiers) -> Event {
    Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: m,
    }
}

fn pack_form(app: &App) -> &PackForm {
    match &app.mode {
        Mode::Pack(f) => f,
        _ => panic!("expected Mode::Pack"),
    }
}

fn painted_texts(out: &egui::FullOutput) -> String {
    let mut s = String::new();
    for c in &out.shapes {
        if let egui::Shape::Text(t) = &c.shape
            && SCREEN.contains_rect(t.visual_bounding_rect())
            && c.clip_rect.contains_rect(t.visual_bounding_rect())
        {
            s.push_str(t.galley.text());
            s.push('\n');
        }
    }
    s
}

fn text_center(out: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
    out.shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t)
            if t.galley.text() == label
                && SCREEN.contains_rect(t.visual_bounding_rect())
                && c.clip_rect.contains_rect(t.visual_bounding_rect()) =>
        {
            Some(t.galley.rect.translate(t.pos.to_vec2()).center())
        }
        _ => None,
    })
}

/// Bottom-most painted text with this exact string (e.g. "Pack" button under the "Pack" title).
fn bottom_text_center(out: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
    out.shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t)
                if t.galley.text() == label
                    && SCREEN.contains_rect(t.visual_bounding_rect())
                    && c.clip_rect.contains_rect(t.visual_bounding_rect()) =>
            {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            }
            _ => None,
        })
        .max_by(|a, b| a.y.total_cmp(&b.y))
}

fn click_at(ctx: &egui::Context, app: &mut App, look: &mut Look, pos: egui::Pos2) {
    for events in [
        vec![Event::PointerMoved(pos)],
        vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
        vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    ] {
        frame(ctx, app, look, events);
    }
}

fn click_text(ctx: &egui::Context, app: &mut App, look: &mut Look, label: &str) {
    frame(ctx, app, look, vec![]);
    let out = frame(ctx, app, look, vec![]);
    let pos = text_center(&out, label).unwrap_or_else(|| panic!("{label} not painted"));
    click_at(ctx, app, look, pos);
}

fn click_bottom_text(ctx: &egui::Context, app: &mut App, look: &mut Look, label: &str) {
    frame(ctx, app, look, vec![]);
    let out = frame(ctx, app, look, vec![]);
    let pos = bottom_text_center(&out, label).unwrap_or_else(|| panic!("{label} not painted"));
    click_at(ctx, app, look, pos);
}

fn app_on_pack() -> (
    tempfile::TempDir,
    tempfile::TempDir,
    App,
    egui::Context,
    Look,
) {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::create_dir(src.path().join("d")).unwrap();
    std::fs::write(src.path().join("d/f.txt"), "content").unwrap();
    std::fs::write(src.path().join("report.txt"), "report body").unwrap();
    let open = |p: &std::path::Path| Panel::open(p).unwrap();
    let mut app = App::new(open(src.path()), open(dst.path()));
    while app.panels.iter().any(|p| p.loading().is_some()) {
        app.tick();
    }
    let row = app.panels[0]
        .entries()
        .iter()
        .position(|e| e.name == "report.txt")
        .unwrap();
    app.panels[0].set_cursor(row);
    app.on_key(KeyEvent::new(KeyCode::F(5), KeyModifiers::ALT));
    assert!(matches!(app.mode, Mode::Pack(_)));
    let ctx = egui::Context::default();
    setup_fonts(&ctx);
    let mut look = Look::default();
    for _ in 0..4 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    (src, dst, app, ctx, look)
}

#[test]
fn pack_typed_events_reach_name_and_folder_fields() {
    let (_src, dst, mut app, ctx, mut look) = app_on_pack();

    // let egui field focus and field_active settle over a few frames
    for _ in 0..3 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    app.set_line(String::new(), 0);
    frame(&ctx, &mut app, &mut look, vec![]);
    let typed = ["a", "b", "c"].map(|t| Event::Text(t.into())).to_vec();
    frame(&ctx, &mut app, &mut look, typed);
    frame(&ctx, &mut app, &mut look, vec![Event::Text("d".into())]);
    assert_eq!(pack_form(&app).name.text, "abcd");

    // Tab to Type row: typing letters there does not corrupt File name
    frame(
        &ctx,
        &mut app,
        &mut look,
        vec![press(Key::Tab, Modifiers::NONE)],
    );
    assert_eq!(pack_form(&app).focus, 1);
    frame(&ctx, &mut app, &mut look, vec![Event::Text("z".into())]);
    assert_eq!(pack_form(&app).name.text, "abcd");

    // click Folder label, then type into the Folder field through egui
    click_text(&ctx, &mut app, &mut look, "Folder");
    assert_eq!(pack_form(&app).focus, 2);
    for _ in 0..3 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    app.set_line(String::new(), 0);
    frame(&ctx, &mut app, &mut look, vec![]);
    frame(
        &ctx,
        &mut app,
        &mut look,
        vec![Event::Text("typed-dir".into())],
    );
    assert_eq!(pack_form(&app).folder.text, "typed-dir");

    // Tab from Folder goes to Compression (skipping Age checkbox? Folder 2 -> Compression 3), Shift+Tab back
    frame(
        &ctx,
        &mut app,
        &mut look,
        vec![press(Key::Tab, Modifiers::NONE)],
    );
    assert_eq!(pack_form(&app).focus, 3);
    frame(
        &ctx,
        &mut app,
        &mut look,
        vec![press(Key::Tab, Modifiers::SHIFT)],
    );
    assert_eq!(pack_form(&app).focus, 2);
    assert!(dst.path().exists());
}

#[test]
fn pack_area_rect_stays_inside_screen_and_constant_width() {
    let (_src, _dst, mut app, ctx, mut look) = app_on_pack();
    let id = egui::Id::unique("pack");

    // single-file selection has all 9 types, including every suffix length and hidden-Level tar
    let mut widths = Vec::new();
    for type_idx in [0, 1, 2, 4, 5, 6, 7, 3, 8, 0] {
        app.pack_click(PackClick::Type(type_idx));
        frame(&ctx, &mut app, &mut look, vec![]);
        let out = frame(&ctx, &mut app, &mut look, vec![]);
        let r = ctx
            .memory(|m| m.area_rect(id))
            .expect("pack modal area_rect");
        assert!(SCREEN.contains_rect(r), "modal {r:?} outside {SCREEN:?}");
        widths.push(r.width());
        let has_level = pack_form(&app).level_labels().is_some();
        assert_eq!(
            painted_texts(&out).contains("Compression"),
            has_level,
            "type {type_idx} ({})",
            pack_form(&app).suffix()
        );
    }
    let first = widths[0];
    assert!(
        widths.iter().all(|w| (*w - first).abs() < 0.01),
        "{widths:?}"
    );

    // long error line and long suffix keep width and rect inside the screen
    for msg in [
        "File name is empty".to_owned(),
        format!(
            "Folder is not an existing local directory: /{}",
            "very/long/segment/".repeat(12)
        ),
    ] {
        if let Mode::Pack(f) = &mut app.mode {
            f.error = Some(msg);
        }
        frame(&ctx, &mut app, &mut look, vec![]);
        frame(&ctx, &mut app, &mut look, vec![]);
        let _ = frame(&ctx, &mut app, &mut look, vec![]);
        let r = ctx.memory(|m| m.area_rect(id)).unwrap();
        assert!(SCREEN.contains_rect(r), "with error: {r:?}");
        assert!((r.width() - first).abs() < 0.01, "width changed to {r:?}");
    }
}

#[test]
fn pack_labels_and_buttons_work_with_mouse() {
    let (src, dst, mut app, ctx, mut look) = app_on_pack();
    // switch to directory d in source so multi types show
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    let row = app.panels[0]
        .entries()
        .iter()
        .position(|e| e.name == "d")
        .unwrap();
    app.panels[0].set_cursor(row);
    app.on_key(KeyEvent::new(KeyCode::F(5), KeyModifiers::ALT));
    assert_eq!(pack_form(&app).suffix(), ".zip");

    // Type label cycles type (and suffix text is painted behind the name field)
    click_text(&ctx, &mut app, &mut look, "Type");
    assert_eq!(pack_form(&app).suffix(), ".tar.xz");
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    assert!(painted_texts(&out).contains(".tar.xz"));

    // File name label focuses Name row; Pack click with empty name fails inline, spawns nothing
    click_text(&ctx, &mut app, &mut look, "File name");
    assert_eq!(pack_form(&app).focus, 0);
    app.set_line(String::new(), 0);
    click_bottom_text(&ctx, &mut app, &mut look, "Pack");
    assert!(matches!(&app.mode, Mode::Pack(f) if f.error.is_some()));
    assert_eq!(std::fs::read_dir(dst.path()).unwrap().count(), 0);

    // Footer shows Pack footer, not panel footer
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    let texts = painted_texts(&out);
    assert!(texts.contains("F4 Pack") && texts.contains("F10 Close") && texts.contains("F1 Help"));

    // Cancel button closes without packing
    click_text(&ctx, &mut app, &mut look, "Cancel");
    assert!(matches!(app.mode, Mode::Normal));

    // Mouse Pack button with valid name packs into dst
    app.on_key(KeyEvent::new(KeyCode::F(5), KeyModifiers::ALT));
    assert!(matches!(app.mode, Mode::Pack(_)));
    click_bottom_text(&ctx, &mut app, &mut look, "Pack");
    for _ in 0..5000 {
        app.tick();
        if matches!(app.mode, Mode::Normal) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(
        matches!(app.mode, Mode::Normal),
        "mouse Pack did not finish"
    );
    assert!(dst.path().join("d.zip").is_file());
    assert!(src.path().join("d").is_dir());
}

#[test]
fn pack_type_dropdown_selects_option_by_mouse() {
    let (_src, _dst, mut app, ctx, mut look) = app_on_pack();
    assert_eq!(pack_form(&app).suffix(), ".zip");
    // ComboBox header currently shows "zip" (suffix label behind name is ".zip")
    click_text(&ctx, &mut app, &mut look, "zip");
    frame(&ctx, &mut app, &mut look, vec![]);
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    let pos = text_center(&out, "tar.gz").expect("dropdown option tar.gz painted");
    click_at(&ctx, &mut app, &mut look, pos);
    assert_eq!(pack_form(&app).suffix(), ".tar.gz");
    assert_eq!(pack_form(&app).name.text, "report");

    // Compression dropdown option click and Compression label cycle (tar.gz has Gz levels)
    click_text(&ctx, &mut app, &mut look, "-6 (default)");
    frame(&ctx, &mut app, &mut look, vec![]);
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    let pos = text_center(&out, "-9 (max)").expect("dropdown option -9 (max) painted");
    click_at(&ctx, &mut app, &mut look, pos);
    assert_eq!(pack_form(&app).level_idx, 3);
    assert_eq!(pack_form(&app).focus, 3);

    click_text(&ctx, &mut app, &mut look, "Compression");
    assert_eq!(pack_form(&app).level_idx, 0); // wrapped 3 -> 0
}

#[test]
fn pack_footer_buttons_receive_clicks_above_backdrop() {
    let (_src, _dst, mut app, ctx, mut look) = app_on_pack();

    // F1 Help footer button opens help without closing Pack
    click_text(&ctx, &mut app, &mut look, "F1 Help");
    assert!(app.help, "footer F1 Help click did not open help");
    assert!(
        matches!(app.mode, Mode::Pack(_)),
        "footer F1 Help closed Pack"
    );
    app.help_key(KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE));
    frame(&ctx, &mut app, &mut look, vec![]);
    assert!(!app.help);

    // F4 Pack footer button runs Pack (fails inline on empty name rather than closing dialog)
    app.set_line(String::new(), 0);
    click_text(&ctx, &mut app, &mut look, "F4 Pack");
    assert!(
        matches!(&app.mode, Mode::Pack(f) if f.error.is_some()),
        "footer F4 Pack click did not reach Pack confirm"
    );

    // F10 Close footer button closes Pack
    click_text(&ctx, &mut app, &mut look, "F10 Close");
    assert!(matches!(app.mode, Mode::Normal), "footer F10 click failed");

    // outside click on a panel row closes Pack via Esc and does not act on the panel row
    let cursor_before = app.panels[0].current().map(|e| e.name.clone());
    app.on_key(KeyEvent::new(KeyCode::F(5), KeyModifiers::ALT));
    assert!(matches!(app.mode, Mode::Pack(_)));
    click_at(&ctx, &mut app, &mut look, egui::pos2(30.0, 250.0));
    frame(&ctx, &mut app, &mut look, vec![]);
    assert!(
        matches!(app.mode, Mode::Normal),
        "outside click did not close Pack"
    );
    assert_eq!(
        app.panels[0].current().map(|e| e.name.clone()),
        cursor_before
    );
}

#[test]
fn pack_password_checkbox_and_masked_row_typing_and_clicks() {
    fn label_rect(out: &egui::FullOutput, label: &str) -> Option<egui::Rect> {
        out.shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Text(t)
                if t.galley.text() == label
                    && SCREEN.contains_rect(t.visual_bounding_rect())
                    && c.clip_rect.contains_rect(t.visual_bounding_rect()) =>
            {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
    }
    fn modal_w(ctx: &egui::Context) -> f32 {
        let r = ctx
            .memory(|m| m.area_rect(egui::Id::unique("pack")))
            .expect("pack modal area_rect");
        assert!(SCREEN.contains_rect(r));
        r.width()
    }

    let (_src, dst, mut app, ctx, mut look) = app_on_pack();
    for _ in 0..3 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    let w0 = modal_w(&ctx);

    // label click toggles password checkbox on, focuses row 4, narrows Type to zip / 7z
    click_text(&ctx, &mut app, &mut look, "Encrypt with password");
    assert!(pack_form(&app).password && !pack_form(&app).age);
    assert_eq!(pack_form(&app).focus, 4);
    assert_eq!(pack_form(&app).type_labels(), ["zip", "7z"]);
    assert!((modal_w(&ctx) - w0).abs() < 0.01);

    // native checkbox squares respond to mouse: age checkbox turns age on and password off
    for _ in 0..4 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    let age_lr = label_rect(&out, "Encrypt with age").expect("age label");
    let pw_lr = label_rect(&out, "Encrypt with password").expect("password label");
    click_at(
        &ctx,
        &mut app,
        &mut look,
        egui::pos2(pw_lr.right() + 20.0, age_lr.center().y),
    );
    assert!(pack_form(&app).age && !pack_form(&app).password);
    assert!((modal_w(&ctx) - w0).abs() < 0.01);

    // and password native checkbox square turns password back on, age off (fresh rect after grow)
    for _ in 0..4 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    let out2 = frame(&ctx, &mut app, &mut look, vec![]);
    let pw_lr2 = label_rect(&out2, "Encrypt with password").expect("password label");
    click_at(
        &ctx,
        &mut app,
        &mut look,
        egui::pos2(pw_lr2.right() + 20.0, pw_lr2.center().y),
    );
    assert!(pack_form(&app).password && !pack_form(&app).age);
    assert!((modal_w(&ctx) - w0).abs() < 0.01);

    // native Name field first (sets egui field_active), then mouse straight to masked Password row
    click_text(&ctx, &mut app, &mut look, "File name");
    for _ in 0..3 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    frame(&ctx, &mut app, &mut look, vec![Event::Text("x".into())]);
    assert_eq!(pack_form(&app).name.text, "reportx");

    click_text(&ctx, &mut app, &mut look, "Password");
    assert_eq!(pack_form(&app).focus, 5);
    // immediate text in next frame after mouse switch from native row must not be dropped
    frame(&ctx, &mut app, &mut look, vec![Event::Text("Zq9".into())]);
    frame(&ctx, &mut app, &mut look, vec![Event::Text("x7".into())]);
    assert_eq!(pack_form(&app).password_text.text, "Zq9x7");

    let out = frame(&ctx, &mut app, &mut look, vec![]);
    let painted = painted_texts(&out);
    assert!(!painted.contains("Zq9x7"), "password leaked in paint");
    assert!(painted.contains("*****"), "stars not painted");

    // native -> masked again + immediate paste works too
    click_text(&ctx, &mut app, &mut look, "Folder");
    assert_eq!(pack_form(&app).focus, 2);
    frame(&ctx, &mut app, &mut look, vec![Event::Text("y".into())]);
    click_text(&ctx, &mut app, &mut look, "Password");
    frame(&ctx, &mut app, &mut look, vec![Event::Paste("-99".into())]);
    assert_eq!(pack_form(&app).password_text.text, "Zq9x7-99");
    assert_eq!(pack_form(&app).password_view().text, "********");
    assert!((modal_w(&ctx) - w0).abs() < 0.01);

    // Esc closes without writing anything
    frame(
        &ctx,
        &mut app,
        &mut look,
        vec![press(Key::Escape, Modifiers::NONE)],
    );
    assert!(matches!(app.mode, Mode::Normal));
    assert_eq!(std::fs::read_dir(dst.path()).unwrap().count(), 0);
}
