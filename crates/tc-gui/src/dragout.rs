//! Drag files out of tc to Explorer / Finder (Windows, macOS): copy only, the source stays.

use crate::icon;
use eframe::egui;
use tc_gui::app::App;

/// An internal panel drag that leaves the window becomes a native OS drag of its files.
pub fn poll(ctx: &egui::Context, frame: &eframe::Frame, app: &mut App) {
    let outside = ctx.input(|i| {
        i.pointer.primary_down()
            && i.pointer
                .latest_pos()
                .is_none_or(|p| !i.content_rect().contains(p))
    });
    if !outside {
        return;
    }
    let Some(files) = app.drag_out() else {
        return;
    };
    let image = drag::Image::Raw(bmp(&icon::floppy_rgba(), icon::N));
    let opts = drag::Options::default(); // DragMode::Copy
    if let Err(e) = drag::start_drag(frame, drag::DragItem::Files(files), image, |_, _| {}, opts) {
        app.note = format!("drag: {e}");
    }
}

/// 32-bit bottom-up BMP of a square `n` x `n` RGBA image (Windows WIC and macOS NSImage read it).
fn bmp(rgba: &[u8], n: u32) -> Vec<u8> {
    let size = n * n * 4;
    let mut out = Vec::with_capacity(54 + size as usize);
    out.extend(b"BM");
    for v in [54 + size, 0, 54, 40, n, n] {
        out.extend(v.to_le_bytes());
    }
    out.extend(1u16.to_le_bytes()); // planes
    out.extend(32u16.to_le_bytes()); // bits per pixel
    for v in [0, size, 2835, 2835, 0, 0] {
        out.extend(v.to_le_bytes()); // BI_RGB, image size, 72 dpi, palette
    }
    for row in rgba.chunks_exact(n as usize * 4).rev() {
        for p in row.as_chunks::<4>().0 {
            out.extend([p[2], p[1], p[0], p[3]]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn bmp_header_and_pixel_order() {
        let b = super::bmp(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16], 2);
        assert_eq!((&b[..2], b.len()), (&b"BM"[..], 54 + 16));
        assert_eq!(u32::from_le_bytes(b[2..6].try_into().unwrap()), 70);
        // bottom row first, BGRA
        assert_eq!(&b[54..62], &[11, 10, 9, 12, 15, 14, 13, 16]);
    }
}
