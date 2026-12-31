use super::chrome::{footer, mod_bar};
use super::{Look, Mode, draw, setup_fonts};
use eframe::egui::{self, Button, Event, Modifiers, PointerButton, RawInput, Sense};
use tc_core::panel::Panel;
use tc_gui::app::{App, FOOTER, ModBar};
use tc_gui::{KeyCode, KeyEvent, KeyModifiers};

const SCREEN: egui::Rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(900.0, 500.0));

fn shift() -> Modifiers {
    Modifiers {
        shift: true,
        ..Modifiers::NONE
    }
}

fn alt() -> Modifiers {
    Modifiers {
        alt: true,
        ..Modifiers::NONE
    }
}

fn ctrl() -> Modifiers {
    Modifiers {
        ctrl: true,
        ..Modifiers::NONE
    }
}

fn draw_frame(
    ctx: &egui::Context,
    app: &mut App,
    look: &mut Look,
    screen: egui::Rect,
    events: Vec<Event>,
) -> egui::FullOutput {
    let input = RawInput {
        events,
        screen_rect: Some(screen),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| draw(ui, app, look));
    out.textures_delta.clear();
    out
}

fn painted_texts(out: &egui::FullOutput, screen: egui::Rect) -> String {
    let mut texts = String::new();
    for c in &out.shapes {
        if let egui::Shape::Text(t) = &c.shape
            && screen.contains_rect(t.visual_bounding_rect())
            && c.clip_rect.contains_rect(t.visual_bounding_rect())
        {
            texts.push_str(t.galley.text());
            texts.push('\n');
        }
    }
    texts
}

fn probe_footer(
    ctx: &egui::Context,
    app: &mut App,
    screen: egui::Rect,
    m: Modifiers,
) -> (egui::Rect, egui::Rect) {
    let input = RawInput {
        events: vec![Event::ModifiersChanged(m)],
        screen_rect: Some(screen),
        ..Default::default()
    };
    let mut measured = (egui::Rect::ZERO, egui::Rect::ZERO);
    let mut out = ctx.run_ui(input, |ui| {
        let f = egui::Panel::bottom("footer")
            .show(ui, |ui| footer(ui, app))
            .response
            .rect;
        measured = (f, ui.available_rect_before_wrap());
    });
    out.textures_delta.clear();
    measured
}

#[test]
fn mod_bar_maps_modifiers_and_altgr() {
    let cmd = Modifiers {
        mac_cmd: true,
        ..Modifiers::NONE
    };
    let other = Modifiers {
        alt: true,
        ctrl: true,
        ..Modifiers::NONE
    };
    let all = Modifiers {
        shift: true,
        alt: true,
        ctrl: true,
        ..Modifiers::NONE
    };
    assert_eq!(mod_bar(Modifiers::NONE), ModBar::Normal);
    assert_eq!(mod_bar(shift()), ModBar::Shift);
    assert_eq!(mod_bar(alt()), ModBar::Alt);
    assert_eq!(mod_bar(ctrl()), ModBar::Ctrl);
    assert_eq!(mod_bar(cmd), ModBar::Ctrl); // Cmd on macOS counts as Ctrl
    assert_eq!(
        mod_bar(Modifiers {
            shift: true,
            ..alt()
        }),
        ModBar::AltShift
    );
    assert_eq!(
        mod_bar(Modifiers {
            shift: true,
            ..ctrl()
        }),
        ModBar::CtrlShift
    );
    assert_eq!(mod_bar(Modifiers { shift: true, ..cmd }), ModBar::CtrlShift);
    assert_eq!(mod_bar(other), ModBar::Other); // Ctrl+Alt / Windows AltGr
    assert_eq!(mod_bar(all), ModBar::Other);
}

/// Bottom panel height, remaining main area and drawn panel frames never move across modifier bars.
#[test]
fn modifier_bars_keep_panel_and_main_rects_identical() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), "hi\n").unwrap();
    for width in [900.0, 420.0] {
        let screen = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(width, 500.0));
        let open = || Panel::open(tmp.path()).unwrap();
        let mut app = App::new(open(), open());
        while app.panels.iter().any(|p| p.loading().is_some()) {
            app.tick();
        }
        let ctx = egui::Context::default();
        setup_fonts(&ctx);

        // (modifiers, expected text fragment, forbidden text fragment) on Mode::Normal
        let normal_cases = [
            (Modifiers::NONE, "F1 Help", "S-F2 Compare"),
            (shift(), "S-F2 Compare", "F1 Help"),
            (alt(), "A-F1 Drives left", "F1 Help"),
            (ctrl(), "C-F3 Sort name", "F1 Help"),
            (
                Modifiers {
                    mac_cmd: true,
                    ..Modifiers::NONE
                },
                "C-F3 Sort name",
                "F1 Help",
            ),
            (
                Modifiers {
                    shift: true,
                    ..alt()
                },
                "AS-F6 Unpack here",
                "F1 Help",
            ),
            (
                Modifiers {
                    shift: true,
                    ctrl: true,
                    ..Modifiers::NONE
                },
                "CS-F5 Symlink",
                "F1 Help",
            ),
            (
                Modifiers {
                    alt: true,
                    ..ctrl()
                },
                "",
                "F1 Help",
            ), // Other -> empty row
            (
                Modifiers {
                    shift: true,
                    alt: true,
                    ctrl: true,
                    ..Modifiers::NONE
                },
                "",
                "F1 Help",
            ), // Other -> empty row
        ];
        let mut baseline = None;
        for (m, want, forbidden) in normal_cases {
            let (footer_rect, main_rect) = probe_footer(&ctx, &mut app, screen, m);
            let mut look = Look::default();
            let out = draw_frame(
                &ctx,
                &mut app,
                &mut look,
                screen,
                vec![Event::ModifiersChanged(m)],
            );
            let texts = painted_texts(&out, screen);
            if !want.is_empty() {
                assert!(
                    texts.contains(want),
                    "width {width}: {want} missing in {texts}"
                );
            }
            assert!(
                !texts.contains(forbidden),
                "width {width}: {forbidden} still shown"
            );
            if m.alt && m.ctrl {
                assert!(
                    !texts.contains("S-F2") && !texts.contains("C-F3"),
                    "empty Other bar shows buttons: {texts}"
                );
            }
            let measured = (footer_rect, main_rect, look.panels[0], look.panels[1]);
            match &baseline {
                None => baseline = Some(measured),
                Some(b) => assert_eq!(measured, *b, "width {width}: rects moved for {m:?}"),
            }
        }

        // Zero-button modifier bar in another mode reserves the same bottom row height too.
        app.mode = Mode::Message("dialog".into());
        for m in [
            Modifiers::NONE,
            shift(),
            alt(),
            ctrl(),
            Modifiers {
                alt: true,
                ..ctrl()
            },
        ] {
            let measured = probe_footer(&ctx, &mut app, screen, m);
            assert_eq!(
                Some(measured),
                baseline.map(|b| (b.0, b.1)),
                "empty bar {m:?}"
            );
        }
    }
}

/// The fixed Normal row height equals the previous plain `ui.horizontal` footer height to the pixel.
#[test]
fn normal_footer_height_matches_plain_horizontal_row() {
    let tmp = tempfile::tempdir().unwrap();
    let open = || Panel::open(tmp.path()).unwrap();
    let mut app = App::new(open(), open());
    let ctx = egui::Context::default();
    setup_fonts(&ctx);
    let input = RawInput {
        screen_rect: Some(SCREEN),
        ..Default::default()
    };
    let mut reference = egui::Rect::ZERO;
    let mut out = ctx.run_ui(input.clone(), |ui| {
        reference = egui::Panel::bottom("ref-footer")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (label, ..) in &FOOTER {
                        ui.add(Button::new(*label).sense(Sense::CLICK));
                    }
                });
            })
            .response
            .rect;
    });
    out.textures_delta.clear();
    let mut actual = egui::Rect::ZERO;
    let mut out = ctx.run_ui(input, |ui| {
        actual = egui::Panel::bottom("footer")
            .show(ui, |ui| footer(ui, &mut app))
            .response
            .rect;
    });
    out.textures_delta.clear();
    assert!(
        (reference.height() - actual.height()).abs() < 0.01,
        "{reference:?} vs {actual:?}"
    );
    assert!(
        (reference.top() - actual.top()).abs() < 0.01,
        "{reference:?} vs {actual:?}"
    );
}

fn text_center(out: &egui::FullOutput, label: &str) -> egui::Pos2 {
    out.shapes
        .iter()
        .find_map(|c| match &c.shape {
            egui::Shape::Text(t)
                if t.galley.text() == label
                    && SCREEN.contains_rect(t.visual_bounding_rect())
                    && c.clip_rect.contains_rect(t.visual_bounding_rect()) =>
            {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{label} not painted"))
}

fn click_label(ctx: &egui::Context, app: &mut App, look: &mut Look, m: Modifiers, label: &str) {
    let out = draw_frame(ctx, app, look, SCREEN, vec![Event::ModifiersChanged(m)]);
    let pos = text_center(&out, label);
    for events in [
        vec![Event::ModifiersChanged(m), Event::PointerMoved(pos)],
        vec![
            Event::ModifiersChanged(m),
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: m,
            },
        ],
        vec![
            Event::ModifiersChanged(m),
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: m,
            },
        ],
    ] {
        draw_frame(ctx, app, look, SCREEN, events);
    }
}

#[test]
fn modifier_footer_buttons_click_through_on_key() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("note.rs"), "fn main() {}\n").unwrap();
    let open = || Panel::open(tmp.path()).unwrap();
    let (ctx, mut look) = (egui::Context::default(), Look::default());
    setup_fonts(&ctx);

    // Alt+F7 Find clicked on panels with Alt held -> opens the find form
    let mut app = App::new(open(), open());
    while app.panels.iter().any(|p| p.loading().is_some()) {
        app.tick();
    }
    click_label(&ctx, &mut app, &mut look, alt(), "A-F7 Find");
    assert!(
        matches!(app.mode, Mode::FindForm(_)),
        "Alt+F7 click did not run"
    );

    // Modifier bar inside a non-footer-active context (editor error popup): click still calls on_key.
    let mut edit_app = App::new(open(), open());
    while edit_app.panels.iter().any(|p| p.loading().is_some()) {
        edit_app.tick();
    }
    let row = edit_app.panels[0]
        .entries()
        .iter()
        .position(|e| e.name == "note.rs")
        .unwrap();
    edit_app.panels[0].set_cursor(row);
    edit_app.on_key(KeyEvent::new(KeyCode::F(4), KeyModifiers::NONE));
    for _ in 0..2000 {
        if matches!(edit_app.mode, Mode::Edit { .. }) {
            break;
        }
        edit_app.tick();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(matches!(edit_app.mode, Mode::Edit { .. }));
    if let Mode::Edit { error, .. } = &mut edit_app.mode {
        *error = Some("changed on disk".into());
    }
    assert!(!edit_app.footer_active());
    click_label(&ctx, &mut edit_app, &mut look, shift(), "S-F3 Prev match");
    assert!(
        matches!(&edit_app.mode, Mode::Edit { error: None, .. }),
        "modifier click was blocked by footer_active"
    );
}

fn find_text_center(out: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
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

#[test]
fn modifier_bar_vertical_wheel_scrolls_horizontally() {
    let tmp = tempfile::tempdir().unwrap();
    let open = || Panel::open(tmp.path()).unwrap();
    let mut app = App::new(open(), open());
    let (ctx, mut look) = (egui::Context::default(), Look::default());
    setup_fonts(&ctx);
    let m = ctrl();

    let first = draw_frame(
        &ctx,
        &mut app,
        &mut look,
        SCREEN,
        vec![Event::ModifiersChanged(m)],
    );
    assert!(painted_texts(&first, SCREEN).contains("C-F3 Sort name"));
    assert!(!painted_texts(&first, SCREEN).contains("Ctrl+P Processes"));
    let x_before = find_text_center(&first, "C-F3 Sort name").unwrap().x;

    let pos = egui::pos2(SCREEN.center().x, SCREEN.bottom() - 12.0);
    let wheel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, -1.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: m,
    };
    let mut last = draw_frame(
        &ctx,
        &mut app,
        &mut look,
        SCREEN,
        vec![Event::ModifiersChanged(m)],
    );
    for _ in 0..25 {
        last = draw_frame(
            &ctx,
            &mut app,
            &mut look,
            SCREEN,
            vec![
                Event::ModifiersChanged(m),
                Event::PointerMoved(pos),
                wheel.clone(),
            ],
        );
    }
    for _ in 0..4 {
        last = draw_frame(
            &ctx,
            &mut app,
            &mut look,
            SCREEN,
            vec![Event::ModifiersChanged(m)],
        );
    }
    let x_after = find_text_center(&last, "C-F3 Sort name").map_or(f32::NEG_INFINITY, |p| p.x);
    assert!(
        x_after < x_before - 10.0,
        "bar did not scroll on vertical wheel: {x_before} -> {x_after}"
    );
    assert!(
        painted_texts(&last, SCREEN).contains("Ctrl+P Processes"),
        "rightmost Ctrl button not reachable by vertical wheel"
    );

    draw_frame(
        &ctx,
        &mut app,
        &mut look,
        SCREEN,
        vec![Event::ModifiersChanged(alt())],
    );
    let back = draw_frame(
        &ctx,
        &mut app,
        &mut look,
        SCREEN,
        vec![Event::ModifiersChanged(m)],
    );
    let x_reset = find_text_center(&back, "C-F3 Sort name").unwrap().x;
    assert!(
        (x_reset - x_before).abs() < 0.5,
        "bar switch did not reset scroll: {x_before} -> {x_reset}"
    );

    // Ctrl scrolled right -> release Ctrl (Normal bar) -> Ctrl again: offset resets too
    for _ in 0..25 {
        let _ = draw_frame(
            &ctx,
            &mut app,
            &mut look,
            SCREEN,
            vec![
                Event::ModifiersChanged(m),
                Event::PointerMoved(pos),
                wheel.clone(),
            ],
        );
    }
    for _ in 0..4 {
        let _ = draw_frame(
            &ctx,
            &mut app,
            &mut look,
            SCREEN,
            vec![Event::ModifiersChanged(Modifiers::NONE)],
        );
    }
    let back_ctrl = draw_frame(
        &ctx,
        &mut app,
        &mut look,
        SCREEN,
        vec![Event::ModifiersChanged(m)],
    );
    let x_back_ctrl = find_text_center(&back_ctrl, "C-F3 Sort name").unwrap().x;
    assert!(
        (x_back_ctrl - x_before).abs() < 0.5,
        "Normal bar between Ctrl holds kept stale scroll offset: {x_before} -> {x_back_ctrl}"
    );
}
