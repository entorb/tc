use super::{Look, Mode, draw, setup_fonts};
use crate::keys;
use age::secrecy::ExposeSecret;
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, RawInput};
use tc_core::archive::{self, PackOptions};
use tc_core::panel::Panel;
use tc_gui::app::{AgeKeyForm, App, PackForm};
use tc_gui::{KeyCode, KeyEvent, KeyModifiers};

const SCREEN: egui::Rect =
    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1000.0, 680.0));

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

fn text_rect(out: &egui::FullOutput, label: &str) -> Option<egui::Rect> {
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

fn text_center(out: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
    text_rect(out, label).map(|r| r.center())
}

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

fn modal_w(ctx: &egui::Context, name: &str) -> f32 {
    let r = ctx
        .memory(|m| m.area_rect(egui::Id::unique(name)))
        .unwrap_or_else(|| panic!("{name} modal area_rect missing"));
    assert!(SCREEN.contains_rect(r), "modal {r:?} outside {SCREEN:?}");
    r.width()
}

fn pack_form(app: &App) -> &PackForm {
    match &app.mode {
        Mode::Pack(f) => f,
        _ => panic!("expected Mode::Pack"),
    }
}

fn age_form(app: &App) -> &AgeKeyForm {
    match &app.mode {
        Mode::AgeKey(f) => f,
        _ => panic!("expected Mode::AgeKey"),
    }
}

fn wait_age_error(ctx: &egui::Context, app: &mut App, look: &mut Look) {
    for _ in 0..5000 {
        if matches!(&app.mode, Mode::AgeKey(f) if f.error.is_some()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
        frame(ctx, app, look, vec![]);
    }
    panic!("age confirm worker did not return inline error to form");
}

struct Fixture {
    src: tempfile::TempDir,
    dst: tempfile::TempDir,
    k1: std::path::PathBuf,
    k2: std::path::PathBuf,
}

fn fixture() -> Fixture {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();
    let make_key = |stem: &str| {
        #[allow(deprecated)]
        let sk = ::age::x25519::Identity::generate();
        let sec = sk.to_string();
        let kp = src.path().join(format!("{stem}.key"));
        let pp = src.path().join(format!("{stem}.pub"));
        std::fs::write(&kp, format!("{}\n", sec.expose_secret())).unwrap();
        std::fs::write(&pp, format!("{}\n", sk.to_public())).unwrap();
        (kp, pp)
    };
    let (k1, p1) = make_key("one");
    let (k2, _p2) = make_key("two");
    std::fs::write(src.path().join("report.txt"), b"report body").unwrap();
    let d = src.path().join("d");
    std::fs::create_dir(&d).unwrap();
    std::fs::write(d.join("f.txt"), b"f body").unwrap();
    let arc_path = src.path().join("box.tar.gz.age");
    let (p, c) = Default::default();
    archive::pack(
        &[d],
        &arc_path,
        PackOptions {
            format: tc_core::archive::Format::TarAge(tc_core::archive::Codec::Gz),
            level: 6,
            extreme: false,
            age_pub: Some(p1),
            password: None,
        },
        &p,
        &c,
    )
    .unwrap();
    Fixture { src, dst, k1, k2 }
}

fn open_app(f: &Fixture, cursor_name: &str) -> (App, egui::Context, Look) {
    let open = |p: &std::path::Path| Panel::open(p).unwrap();
    let mut app = App::new(open(f.src.path()), open(f.dst.path()));
    while app.panels.iter().any(|p| p.loading().is_some()) {
        app.tick();
    }
    let row = app.panels[0]
        .entries()
        .iter()
        .position(|e| e.name == cursor_name)
        .unwrap();
    app.panels[0].set_cursor(row);
    let ctx = egui::Context::default();
    setup_fonts(&ctx);
    let mut look = Look::default();
    for _ in 0..4 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    (app, ctx, look)
}

#[test]
fn pack_age_checkbox_click_narrows_type_and_keeps_modal_width() {
    let f = fixture();
    let (mut app, ctx, mut look) = open_app(&f, "report.txt");
    app.on_key(KeyEvent::new(KeyCode::F(5), KeyModifiers::ALT));
    for _ in 0..3 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    let w0 = modal_w(&ctx, "pack");

    // click native checkbox square (right of the label, inside the fixed cell)
    frame(&ctx, &mut app, &mut look, vec![]);
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    let lr = text_rect(&out, "Encrypt with age").expect("age label painted");
    let pw_lr = text_rect(&out, "Encrypt with password").expect("password label painted");
    click_at(
        &ctx,
        &mut app,
        &mut look,
        egui::pos2(pw_lr.right() + 20.0, lr.center().y),
    );
    assert!(
        pack_form(&app).age,
        "native checkbox click did not turn age on"
    );
    assert_eq!(pack_form(&app).type_labels(), ["tar.gz", "tar.xz", "none"]);
    assert!((modal_w(&ctx, "pack") - w0).abs() < 0.01);

    let out = frame(&ctx, &mut app, &mut look, vec![]);
    assert!(painted_texts(&out).contains(".tar.gz.age"));
    assert!(painted_texts(&out).contains("Browse (F2)"));

    // none hides Compression row; width still fixed
    app.pack_click(tc_gui::app::PackClick::Type(2)); // age labels: tar.gz, tar.xz, none
    assert_eq!(pack_form(&app).suffix(), ".age");
    for _ in 0..3 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    assert!(!painted_texts(&out).contains("Compression"));
    assert!(painted_texts(&out).contains(".age\n") || painted_texts(&out).contains(".age"));
    assert!((modal_w(&ctx, "pack") - w0).abs() < 0.01);

    // back to tar.xz shows Compression; width unchanged
    app.pack_click(tc_gui::app::PackClick::Type(1));
    for _ in 0..3 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    assert!(painted_texts(&out).contains("Compression"));
    assert!((modal_w(&ctx, "pack") - w0).abs() < 0.01);
}

#[test]
fn pack_pub_key_typing_browse_and_history_popup_mouse() {
    let f = fixture();
    let (mut app, ctx, mut look) = open_app(&f, "report.txt");
    let pub1 = f.src.path().join("one.pub");
    let pub2 = f.src.path().join("two.pub");
    app.age_pub_hist = vec![pub1.clone(), pub2.clone()];
    app.on_key(KeyEvent::new(KeyCode::F(5), KeyModifiers::ALT));
    app.pack_click(tc_gui::app::PackClick::ToggleAge);
    assert_eq!(pack_form(&app).pub_key.text, pub2.to_string_lossy());

    // label click focuses Public key row, then Event::Text types into its native text_box
    click_text(&ctx, &mut app, &mut look, "Public key");
    assert_eq!(pack_form(&app).focus, 7);
    for _ in 0..4 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    app.set_line(String::new(), 0);
    frame(&ctx, &mut app, &mut look, vec![]);
    frame(
        &ctx,
        &mut app,
        &mut look,
        vec![Event::Text("typed".into()), Event::Text("-key".into())],
    );
    assert_eq!(pack_form(&app).pub_key.text, "typed-key");

    // Ctrl+V style paste through keys::translate_for (Event::Paste)
    frame(
        &ctx,
        &mut app,
        &mut look,
        vec![Event::Paste("/pasted".into())],
    );
    assert_eq!(pack_form(&app).pub_key.text, "typed-key/pasted");

    // Browse button click with scripted pick fills field
    app.age_file_picks.push_back(Some(pub1.clone()));
    click_text(&ctx, &mut app, &mut look, "Browse (F2)");
    assert_eq!(pack_form(&app).pub_key.text, pub1.to_string_lossy());
    assert!(app.age_file_picks.is_empty());

    // ⏷ menu opens in popup layer without changing modal width; item click fills field
    let w_before = modal_w(&ctx, "pack");
    click_text(&ctx, &mut app, &mut look, "⏷");
    for _ in 0..2 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    assert!((modal_w(&ctx, "pack") - w_before).abs() < 0.01);
    let item = pub2.to_string_lossy().into_owned();
    let pos = text_center(&out, &item).expect("history item painted in ⏷ popup");
    click_at(&ctx, &mut app, &mut look, pos);
    frame(&ctx, &mut app, &mut look, vec![]);
    assert_eq!(pack_form(&app).pub_key.text, item);
    assert!((modal_w(&ctx, "pack") - w_before).abs() < 0.01);

    // empty history dropdown shows hint
    app.age_pub_hist.clear();
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    app.on_key(KeyEvent::new(KeyCode::F(5), KeyModifiers::ALT));
    app.pack_click(tc_gui::app::PackClick::ToggleAge);
    click_text(&ctx, &mut app, &mut look, "⏷");
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    assert!(painted_texts(&out).contains("no earlier values"));
}

#[test]
fn age_key_dialog_typing_browse_error_footer_clicks_and_width() {
    let f = fixture();
    let (mut app, ctx, mut look) = open_app(&f, "box.tar.gz.age");
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(&app.mode, Mode::AgeKey(_)));
    for _ in 0..4 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    let w_open = modal_w(&ctx, "age-key");
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    let texts = painted_texts(&out);
    assert!(texts.contains("Decrypt age") && texts.contains("Identity key"));
    assert!(texts.contains("F4 Open") && texts.contains("F10 Close") && texts.contains("F1 Help"));
    assert!(!texts.contains("F4 Unpack"));

    // typing via Event::Text into Identity key field
    for _ in 0..2 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    app.set_line(String::new(), 0);
    frame(&ctx, &mut app, &mut look, vec![]);
    frame(
        &ctx,
        &mut app,
        &mut look,
        vec![Event::Text("bad-key".into())],
    );
    assert_eq!(age_form(&app).key.text, "bad-key");

    // Open button click with bad key shows inline red error and stays in dialog, width constant
    click_bottom_text(&ctx, &mut app, &mut look, "Open");
    wait_age_error(&ctx, &mut app, &mut look);
    for _ in 0..3 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    assert!((modal_w(&ctx, "age-key") - w_open).abs() < 0.01);
    assert!(painted_texts(&out).contains(age_form(&app).error.as_deref().unwrap()));
    assert!(app.panels[0].archive().is_none());

    // Browse button click fills key from scripted queue
    app.age_file_picks.push_back(Some(f.k1.clone()));
    click_text(&ctx, &mut app, &mut look, "Browse (F2)");
    assert_eq!(age_form(&app).key.text, f.k1.to_string_lossy());

    // footer F10 Close click closes dialog
    click_text(&ctx, &mut app, &mut look, "F10 Close");
    assert!(matches!(app.mode, Mode::Normal), "footer F10 click failed");

    // Alt+F6 opens key + folder dialog with same fixed modal width; footer F4 Unpack runs confirm
    app.on_key(KeyEvent::new(KeyCode::F(6), KeyModifiers::ALT));
    assert!(matches!(&app.mode, Mode::AgeKey(f) if f.has_folder()));
    for _ in 0..4 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    assert!((modal_w(&ctx, "age-key") - w_open).abs() < 0.01);
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    assert!(painted_texts(&out).contains("F4 Unpack"));

    // wrong key (f.k2) via F2 on key row -> footer F4 Unpack click fails inline
    app.age_file_picks.push_back(Some(f.k2.clone()));
    frame(
        &ctx,
        &mut app,
        &mut look,
        vec![press(Key::F2, Modifiers::NONE)],
    );
    assert_eq!(age_form(&app).key.text, f.k2.to_string_lossy());
    click_text(&ctx, &mut app, &mut look, "F4 Unpack");
    wait_age_error(&ctx, &mut app, &mut look);
    assert!(!f.dst.path().join("d").exists());

    // Folder field typing via Event::Text after label click
    click_text(&ctx, &mut app, &mut look, "Folder");
    assert_eq!(age_form(&app).focus, 1);
    for _ in 0..4 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }
    app.set_line(String::new(), 0);
    frame(&ctx, &mut app, &mut look, vec![]);
    frame(
        &ctx,
        &mut app,
        &mut look,
        vec![Event::Text("sub-target".into())],
    );
    assert_eq!(age_form(&app).folder.text, "sub-target");

    // Cancel button closes without saving key history
    click_bottom_text(&ctx, &mut app, &mut look, "Cancel");
    assert!(matches!(app.mode, Mode::Normal));
    assert!(app.age_key_hist.is_empty());
}

#[test]
fn age_key_footer_open_and_outside_click_work() {
    let f = fixture();
    let (mut app, ctx, mut look) = open_app(&f, "box.tar.gz.age");
    app.age_key_hist = vec![f.k1.clone()];
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(&app.mode, Mode::AgeKey(_)));
    for _ in 0..3 {
        frame(&ctx, &mut app, &mut look, vec![]);
    }

    // click outside on a panel row closes via Esc and does not touch cursor
    let cursor_before = app.panels[0].current().map(|e| e.name.clone());
    click_at(&ctx, &mut app, &mut look, egui::pos2(30.0, 300.0));
    frame(&ctx, &mut app, &mut look, vec![]);
    assert!(
        matches!(app.mode, Mode::Normal),
        "outside click did not close AgeKey"
    );
    assert_eq!(
        app.panels[0].current().map(|e| e.name.clone()),
        cursor_before
    );

    // reopen and click footer F4 Open: key prefilled from age_key_hist opens the archive
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(&app.mode, Mode::AgeKey(_)));
    click_text(&ctx, &mut app, &mut look, "F4 Open");
    for _ in 0..5000 {
        frame(&ctx, &mut app, &mut look, vec![]);
        if app.panels[0].archive().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(
        app.panels[0].archive().is_some(),
        "footer F4 Open click did not open archive"
    );
}
