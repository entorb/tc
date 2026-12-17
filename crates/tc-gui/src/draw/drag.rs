//! Drag and drop of files: panel to panel, and from outside tc onto a panel.

use super::{ACCENT, Look, TEXT};
use eframe::egui::{self, Align2, Id, LayerId, Order, Stroke, StrokeKind, Ui};
use tc_gui::app::App;

/// After both panels are drawn: drop target frame, the label at the pointer, and the drop itself.
pub(super) fn drag_and_drop(ui: &Ui, app: &mut App, look: &Look) {
    let (pos, released, shift, hovered, dropped) = ui.input(|i| {
        let dropped: Vec<_> = i
            .raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_owned())
            .collect();
        (
            i.pointer.latest_pos(),
            i.pointer.any_released(),
            i.modifiers.shift,
            !i.raw.hovered_files.is_empty(),
            dropped,
        )
    });
    let under = pos.and_then(|p| (0..2).find(|&i| look.panels[i].is_some_and(|r| r.contains(p))));
    if !dropped.is_empty() {
        // some platforms send no pointer moves while the OS drags: fall back to the active panel
        app.drop_files(under.unwrap_or(app.active), dropped);
        return;
    }
    let label = match &app.drag {
        _ if hovered => Some(("Drop to copy here".to_owned(), under)),
        Some((src, paths)) => {
            let verb = if shift { "Move" } else { "Copy" };
            let n = paths.len();
            let what = if n == 1 {
                "1 file".to_owned()
            } else {
                format!("{n} files")
            };
            Some((format!("{verb} {what}"), under.filter(|&i| i != *src)))
        }
        None => None,
    };
    if let Some((text, target)) = label {
        paint(ui, &text, pos, target.and_then(|i| look.panels[i]));
    }
    if released && app.drag.is_some() {
        app.drag_drop(under, shift);
    }
}

/// The drop target's frame and `text` next to the pointer, above everything.
fn paint(ui: &Ui, text: &str, pos: Option<egui::Pos2>, target: Option<egui::Rect>) {
    let painter = ui
        .ctx()
        .layer_painter(LayerId::new(Order::Tooltip, Id::unique("drag")));
    if let Some(r) = target {
        painter.rect_stroke(r, 4.0, Stroke::new(2.0, ACCENT), StrokeKind::Inside);
    }
    if let Some(p) = pos {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let at = p + egui::vec2(14.0, 14.0);
        let rect = painter
            .text(at, Align2::LEFT_TOP, text, font, TEXT)
            .expand(4.0);
        painter.rect_filled(rect, 4.0, egui::Color32::from_black_alpha(200));
        // the background hides the text drawn first: draw it again on top
        let font = egui::TextStyle::Body.resolve(ui.style());
        painter.text(at, Align2::LEFT_TOP, text, font, TEXT);
    }
}
