use super::{Look, Mode, draw, setup_fonts};
use crate::keys;
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, RawInput};
use tc_core::panel::Panel;
use tc_gui::app::{App, PasswordForm};
use tc_gui::{KeyCode, KeyEvent, KeyModifiers};

const SCREEN: egui::Rect =
    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1000.0, 680.0));

const SEVENZ_ENCRYPTED: &str = r#"
377abcaf271c00045dec951b6d0a00000000000023000000000000006607184547e0c6649bf38f04c45e005f57947d3b
10a0c1a96c3920582024c5dd5649d06c67b5352cb7ac1e1861b2b540d678b57b330ee8071890098d250cbae626a69b95
f5f364480e09dfed9e5bd5190c895ecac0085d8620cf4c0732fe845da5c291fdb8c3bf0b842d9085744938f7b2e6a81f
9b87b443f2cab6e3444734fc033f790f18c53632a7a956fe10b8d067a475f7c76672085f77b5d1934dec24a5776b12bd
39c22791cc367bc955f88478f3a55cd3e72387dfc05b015bf317cd24d288f94189694e4cd6d8481c92352d5063c42bde
a989fb8c54091df423b95495a43d9b4bbdacb57d758e66f929877358e35a520beecff16498b733290289c9d892d723f1
200d7f42655fe2fb5501214bf23b89c140cc653c884b7fca3d818b8fd942cab8f0d88d319306efa115ab27704104f72d
a80daa5592cb52bda643d5f6832ffd30987f44ece35f79872b55e6b4596231d261d87ecf358de9dd9e69d1660ba707ed
0b6ce4f0b291dc911565456447fbf47cda6d727ad5b27b6919902b0efc00cdd02bdbb1460e5179311ce0e46a0406d2a8
d4f53a6615d4ab4dbfd9ab84c33406a269c5df783e2bcc3d92ba806e393d9616a59ddec247cd1554d91bbf1f12839707
5b9fd272d90aa2d00be87ec6cd8ea4edf1bd5050dd1d30e3d3f0f7044bbf9a1c5dec9b7b19236dab6b5a567a8cd070d4
ac18bdcec50a4f7c41d9cb330a9c2ed3542adbb7afe8da35d1f4a2d0eed0b0aa708e94e3b6915205b61e0292cb92ee20
bb09ee5b4cfcd9dfcdda745249674d05bfe133aee07563a6475fdf594fba9bc5f2d1bec5a0b757a27b73d57fc76abbb8
dddac3a9197f77a54c0d29bd372550aeb2e603063886bceedcd2470e7588a86f9e50239e012fdc0f1d9452742a0a4b19
98de87e3b3ffe8e94f077299cb29938be89cbc019cb84f455dd2a9b3c8f89d2eb58f9e0cfe444a6624187811a24eff7a
70377bcc1a566ab2379942e8532004c9b0cc652b209505232c1ea76a61027639acc7ba3485b42124cb12a3ca8e45496d
a4f3c0e75bf5071d33b8301f659a170b129d792b3be6b34fd16bf3ccec062ed889ae6f3760c86d152c3ff8a60768e352
b80a3e364ea19b5405f00399628dfb9303e94d805eee0c5e5093d83bb52f861895178a4cdf8796131ef76c6c834c3101
f9563cbc2b30db5fca7bcb777df6f80f05b37e112bd519e02fe4f6e9ad2a81b7a3fec4611d00b673e9cadf1606bc448b
4957afa8c1f8c9b64b3e222ee36e077a85cf1d6004dc4331191745e5ea1bf177362e64694334c212e497565f02c4b55d
a2341e6bd57d709868f0ab783102775b217633ee48e9da9749de8ddc0889c7133f03c86b54cdb29522376e6ee6a6ff38
2b93fa553de110204d91be6a329433a43000783412dd0b7d8686390cfc8398fb1762f13c19b0ceaa80ecc3bdccc029fa
b9e1ef13a2fc2a2d068a355ce0ef3228aafeec25c981293b16e2b37c541e4a852146e81a73d1cd14497963810a0c1fde
2a90d749f65c827829b7d04557e29d4c475eb5311d693d05a487eb8751c0e032d185443a2e8828ad60db68c1d72c3e96
0de65d5148f63a47b11799b1b1c8912e17e0ae0fc7ec273d07d26a66b3d5b5308f3fb69485a021700c12d829d8d419c9
11e57eeeb4a949d22f72b3597dde8dbe19fd0f6eaf9d962392f5f9e4d8129165c7925b2965607d3e48aba579e1c09732
52347aa8ffcd94f65199728aa96a77a277f978b54f86ee81518cf39d8a9781675cd09f202d8c78660d6b806d363295f3
16e82ac4f6534a1428734db44f74d4ed6789b1337a21ea0cc4c282a2b150a1691bb172b7a2197c2fa72d42a5fefcf9be
5ca16d277db5b7ebfb8f505efd8aaa79da7dcde56d1af799c9643f4d7a7ea9c3cacab82e38f768f1801537c66e9e5ee4
4825f2f2d12ec4450c6db452825cf1afaab6b2c4e623a624d9785fbf77b17fe7122b9a6008462c5e9244d4ebd4c4f3b3
7065be4b9414fe58e50c8ce055956d47995386e5c63936212219f02095d18e2c8076d1233d58cad2eb927c482669bc4f
174651e6714d089c2417b9a7fd95f4caed1504852f88c653bc8176c339f1a55d125235e5cefe720a58407cc5bd1b12ef
d83c9c0005ed72d529db896cc5759019a5dc5626370313664a38d0f702dd737ee7515e3ec5944541e7e9977d42ad460a
c2082e34574079315d2814fe3a8511139a56e226c8e870aeb50b69edc748e4c04bddd2f83286334dc2ff41e658c9aaf4
a293e66e64a4f0368a420e6c0aa0a20e547c8dfbc20481f5e0eb146c4a02d19d0c0590a62d52aee25b3fda782807b4de
7b93ae9c5f94d5f3e20e7a70b4ab958c975e2274a4c1d2483c81b5fbd8d33cc110751da1b62b982a993edde32c52e5b7
9f271ffa479cf82aaa36bff9d854a509f49b0ef5e31930966541ad738fd141e1aa69049a3c45950f8e99e327e0969fdf
051596668abf9c0febccf489ac372e97e936ccfbcd4409b4cdedeb1e7d79029240c887e92e3d4cfdeaa0dc9cc95bd47c
4f10ef40e7099233a573f93197939e10ca47ef710ab9338af8a11ac40bf23804e7084a8a37c726e719bc4f9aa2f4b07b
95b8e703da9197b1fac395a28eebff8977fda5dc6bfaba64e00f6f7c4207195ad05ba5bfbcc4b43a8b4fffda003c4e46
cd00eb21151fee18f04f366175781648aed2c1dfbcbedba8cf331cf72a08aeb9e0091af1c21f70c9bbc8efeda38bd1f6
20133b1995e9f508a763627cfdf4ed59f3858355ce32b13220b71379f668b4a13a5eba819370423c771c15dac3117b20
28adf2afa6372b967733403e5bbff14e3e1840c42b98c29e5e624eff3b775cd3c253bca65d45ed800f23c12476ce108d
0b0a3874e34fc2776aa306f99e92a50da4502706ca26fc710bae9530138992bcc789636f1b5a1462d4b37dcc44858d2c
bb713a8494fdd534c0c6d814ba6f647721010165dc34b85052a85c682b3078b2b88087a193b80acc08dbd348b7e2b855
8a2ab967c4c338dbd43ac65e2b2d7dcbccb1f94739df9e71aa502a93657f25da4e3fdc6edd93b780d622a274e997602d
c48f7ea815d7dc7d64614dac9d35ef6c5a8666d00033ff653764086a7795c3680412f8c5841b2a8591ca280fe8eadb6d
f9db57c0e2a1e711f3b376202adcc61e02e31399f38cb40945f3d0945a274f7469e9808ec99229cc39008b44122d8743
6cf7baa41b72837e2610eb6eca363aef5e2c1228d89ef9f86e88af9e7ff42fbb00cf66aa385cb82a52abe7d854c7f517
e6088f95260829592cf4ebb5d479bc8af4d438e1614de409c0e61117e4a595405a037f4e7fc466b7b58b816c0b8263d1
04bdd6369a4f8fa296d2b3b873a754aa003b8d391694b662c36021eca2a672016d64f3bb6b7817d9df746f8f21988055
2d3429599a943f386ad2cc30511053c8be1a13bd93f33e1434aafffaf666eedf1b866f8f3da1e9afab6cdda5771fbe34
20c278eb761380f867b1c8aa3370131d8c1fd86fad03d19c7a780ccef48fb2de0000813307ae0fd59417011724d1cfe4
0428052f1776818da04693cfdf5c74cab4a2067022d0760a91695f1fad1b6dd07720eae47e814899a7c54cfe2efb5020
278599a087b4ad36b7631885c4a4745b69f01124b87d4e90fa697fccc6950dbf3a55c39d7b9cc9340a47e92b0d6f01c0
d21567aa369c142051b5107a1b75d7736c5c305ee43e4fdef4cbb81cad3c46c117a85369ef4b0171c9a6da2678a1c35c
bdbc2d3d0ba74ebb08dc50d120170689c0010980ad00070b01000123030101055d001000000c80f20a011e1c24ba0000
"#;

const RAR4_DATA_ENC: &str = r#"
526172211a0700cf907300000d0000000000000021cb742494330020000000060000000304f729e23a6f695d1d330900
b481000066696c65312e747874cc3eb5eb462ece0300c0ff378c1a8032ef4499d568884719bc06ab6666eec698be4445
d75326394b3ab1c43d7b00400700
"#;

fn unhex(s: &str) -> Vec<u8> {
    let b: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    (0..b.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(std::str::from_utf8(&b[i..i + 2]).unwrap(), 16).unwrap())
        .collect()
}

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

fn text_center(out: &egui::FullOutput, label: &str, bottom: bool) -> Option<egui::Pos2> {
    let mut rects: Vec<_> = out
        .shapes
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
        .collect();
    rects.sort_by(|a, b| a.y.total_cmp(&b.y));
    if bottom {
        rects.last().copied()
    } else {
        rects.first().copied()
    }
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
    let pos = text_center(&out, label, false).unwrap_or_else(|| panic!("{label} not painted"));
    click_at(ctx, app, look, pos);
}

fn click_bottom_text(ctx: &egui::Context, app: &mut App, look: &mut Look, label: &str) {
    frame(ctx, app, look, vec![]);
    let out = frame(ctx, app, look, vec![]);
    let pos = text_center(&out, label, true).unwrap_or_else(|| panic!("{label} not painted"));
    click_at(ctx, app, look, pos);
}

fn modal_w(ctx: &egui::Context, name: &str) -> f32 {
    let r = ctx
        .memory(|m| m.area_rect(egui::Id::unique(name)))
        .unwrap_or_else(|| panic!("{name} modal area_rect missing"));
    assert!(SCREEN.contains_rect(r), "modal {r:?} outside {SCREEN:?}");
    r.width()
}

fn open_app(
    left: &std::path::Path,
    right: &std::path::Path,
    cursor_name: &str,
) -> (App, egui::Context, Look) {
    let mut app = App::new(Panel::open(left).unwrap(), Panel::open(right).unwrap());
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

fn pump_until_prompt(ctx: &egui::Context, app: &mut App, look: &mut Look) {
    for _ in 0..5_000 {
        if matches!(app.mode, Mode::Password(_)) && !matches!(app.mode, Mode::Work(_)) {
            for _ in 0..4 {
                frame(ctx, app, look, vec![]);
            }
            return;
        }
        frame(ctx, app, look, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("password prompt did not open");
}

fn pump_idle(ctx: &egui::Context, app: &mut App, look: &mut Look) {
    for _ in 0..10_000 {
        if !matches!(app.mode, Mode::Work(_)) {
            return;
        }
        frame(ctx, app, look, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("worker did not finish");
}

#[test]
fn secret_text_box_never_writes_widget_edits_or_field_flag() {
    use super::widgets::{field_active, take_field_edit, text_box};
    use tc_core::cmdline::LineEdit;

    let _dir = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    setup_fonts(&ctx);
    let mut l = LineEdit::from("******".to_owned());
    l.cur = 6;
    l.secret = true;

    let run_frame = |events: Vec<Event>| -> egui::Rect {
        let input = RawInput {
            events,
            screen_rect: Some(SCREEN),
            ..Default::default()
        };
        let mut rect = egui::Rect::ZERO;
        let mut out = ctx.run_ui(input, |ui| {
            egui::Window::new("w").show(ui, |ui| {
                rect = text_box(ui, &l, true).rect;
            });
        });
        out.textures_delta.clear();
        rect
    };

    let rect = run_frame(vec![]);
    assert!(!field_active(&ctx), "secret field set field_active flag");
    assert!(take_field_edit(&ctx).is_none());

    let click = rect.center();
    let _ = run_frame(vec![Event::Text("evil".into())]);
    assert!(
        take_field_edit(&ctx).is_none(),
        "text event reached widget slot"
    );
    assert!(!field_active(&ctx));
    let _ = run_frame(vec![
        Event::PointerMoved(click),
        Event::PointerButton {
            pos: click,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
        Event::PointerButton {
            pos: click,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        },
    ]);
    assert!(take_field_edit(&ctx).is_none(), "click caret reached slot");
    assert!(!field_active(&ctx));
    let _ = run_frame(vec![press(Key::ArrowLeft, Modifiers::NONE)]);
    assert!(take_field_edit(&ctx).is_none(), "arrow caret reached slot");
    assert!(!field_active(&ctx));
}

fn form(app: &App) -> &PasswordForm {
    match &app.mode {
        Mode::Password(f) => f,
        _ => panic!("expected Mode::Password"),
    }
}

#[test]
fn password_open_masks_text_events_mouse_paste_help_footer_and_error() {
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    std::fs::write(left.path().join("enc.7z"), unhex(SEVENZ_ENCRYPTED)).unwrap();
    let (mut app, ctx, mut look) = open_app(left.path(), right.path(), "enc.7z");

    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    pump_until_prompt(&ctx, &mut app, &mut look);
    let w_open = modal_w(&ctx, "password");
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    let texts = painted_texts(&out);
    assert!(
        texts.contains("Archive password") && texts.contains("F4 Open"),
        "{texts}"
    );
    assert!(texts.contains("F1 Help") && texts.contains("F10 Close"));
    assert!(
        !texts.lines().any(|l| l == "Folder"),
        "Folder shown on Open"
    );

    // typing via Event::Text reaches App::on_key Char keys (field_active false), never TextEdit
    for ch in ["s", "3", "c", "r", "3", "t", "é"] {
        frame(&ctx, &mut app, &mut look, vec![Event::Text(ch.into())]);
    }
    assert_eq!(form(&app).password.text, "s3cr3té");
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    let texts = painted_texts(&out);
    assert!(texts.contains("*******"), "stars missing: {texts}");
    assert!(
        !texts.contains("s3cr3t") && !texts.contains('é'),
        "plaintext painted: {texts}"
    );

    // set_line with widget stars cannot corrupt real password; multi-char Event::Text pastes
    app.set_line("*******".into(), 3);
    assert_eq!(form(&app).password.text, "s3cr3té");
    frame(
        &ctx,
        &mut app,
        &mut look,
        vec![Event::Text("-pasted".into())],
    );
    // multi-char Event::Text pastes at real caret (moved to char 3 above), password intact
    assert_eq!(form(&app).password.text, "s3c-pastedr3té");
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    assert!(painted_texts(&out).contains("*************"));
    assert!(!painted_texts(&out).contains("s3c"));

    // click Password label keeps focus on row 0; Open button verifies wrong password inline
    click_text(&ctx, &mut app, &mut look, "Password");
    assert_eq!(form(&app).focus, 0);
    click_bottom_text(&ctx, &mut app, &mut look, "Open");
    pump_idle(&ctx, &mut app, &mut look);
    assert_eq!(form(&app).error.as_deref(), Some("Wrong password"));
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    let texts = painted_texts(&out);
    assert!(texts.contains("Wrong password"));
    assert!(!texts.contains("s3cr3t") && !texts.contains('é'));
    assert!((modal_w(&ctx, "password") - w_open).abs() < 0.01);

    // F1 opens password help, F1 closes it
    frame(
        &ctx,
        &mut app,
        &mut look,
        vec![press(Key::F1, Modifiers::NONE)],
    );
    assert!(app.help && app.help_text().1 == tc_gui::fmt::HELP_PASSWORD);
    frame(
        &ctx,
        &mut app,
        &mut look,
        vec![press(Key::F1, Modifiers::NONE)],
    );
    assert!(!app.help);

    // footer F10 Close click closes dialog (footer not blocked by modal backdrop)
    click_text(&ctx, &mut app, &mut look, "F10 Close");
    assert!(
        matches!(app.mode, Mode::Normal),
        "footer F10 click did not close"
    );
}

#[test]
fn password_unpack_prompt_folder_click_and_button_unpack() {
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    std::fs::write(left.path().join("a.rar"), unhex(RAR4_DATA_ENC)).unwrap();
    let (mut app, ctx, mut look) = open_app(left.path(), right.path(), "a.rar");

    app.on_key(KeyEvent::new(KeyCode::F(6), KeyModifiers::ALT));
    pump_until_prompt(&ctx, &mut app, &mut look);
    assert!(form(&app).has_folder());
    let w_unpack = modal_w(&ctx, "password");
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    let texts = painted_texts(&out);
    assert!(texts.contains("F4 Unpack") && texts.lines().any(|l| l == "Folder"));

    // Click Folder label, type into Folder via Event::Text; password stays untouched
    click_text(&ctx, &mut app, &mut look, "Folder");
    assert_eq!(form(&app).focus, 1);
    frame(&ctx, &mut app, &mut look, vec![Event::Text("xyz".into())]);
    assert!(form(&app).folder.text.ends_with("xyz"));
    assert!(form(&app).password.text.is_empty());

    // Click Password label, type password via Event::Text, Folder unchanged
    click_text(&ctx, &mut app, &mut look, "Password");
    assert_eq!(form(&app).focus, 0);
    let folder_before = form(&app).folder.text.clone();
    frame(
        &ctx,
        &mut app,
        &mut look,
        vec![Event::Text("password".into())],
    );
    assert_eq!(form(&app).password.text, "password");
    assert_eq!(form(&app).folder.text, folder_before);
    let out = frame(&ctx, &mut app, &mut look, vec![]);
    let texts = painted_texts(&out);
    assert!(texts.contains("********") && !texts.lines().any(|l| l.trim() == "password"));
    assert!((modal_w(&ctx, "password") - w_unpack).abs() < 0.01);

    // Point Folder at a real destination via field edit and click Unpack button
    click_text(&ctx, &mut app, &mut look, "Folder");
    let target = right.path().join("simout");
    app.set_line(target.to_string_lossy().into_owned(), 0);
    click_bottom_text(&ctx, &mut app, &mut look, "Unpack");
    pump_idle(&ctx, &mut app, &mut look);
    for _ in 0..20 {
        if matches!(app.mode, Mode::Normal) {
            break;
        }
        frame(&ctx, &mut app, &mut look, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(matches!(app.mode, Mode::Normal));
    assert_eq!(std::fs::read(target.join("file1.txt")).unwrap(), b"file1\n");
}
