//! Alt+F5 pack the marked entries into a new archive, Alt+F6 unpack archives; local panels only.

use super::{App, Done, Mode, Op};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use tc_core::archive::{self, Archive, Format};
use tc_core::cmdline::LineEdit;

const LOCAL: &str = "Pack and unpack work on local panels only.";

impl App {
    /// Directory the prompts start in: the other panel's, unless that one is no local directory.
    fn pack_dir(&self) -> PathBuf {
        let other = &self.panels[1 - self.active];
        let p = if other.remote().is_some() || other.archive().is_some() || other.is_virtual() {
            &self.panels[self.active]
        } else {
            other
        };
        p.path().to_owned()
    }

    fn pack_local(&mut self) -> bool {
        let p = &self.panels[self.active];
        let ok = p.remote().is_none() && p.archive().is_none();
        if !ok {
            self.mode = Mode::Message(LOCAL.into());
        }
        ok
    }

    /// Alt+F5: asks the archive path; one entry is named after itself, several after the directory.
    pub(super) fn pack_open(&mut self) {
        if !self.pack_local() {
            return;
        }
        let panel = &self.panels[self.active];
        let targets = panel.targets();
        let stem = match targets.as_slice() {
            [] => return,
            [one] => one.file_name(),
            _ => panel.path().file_name(),
        };
        let stem = stem.map_or_else(|| "archive".into(), |s| s.to_string_lossy());
        let text = self.pack_dir().join(format!("{stem}.zip"));
        let text = LineEdit::from(text.to_string_lossy().into_owned());
        self.mode = Mode::Transfer(Op::Pack, targets, text);
    }

    /// Marked archives (else the cursor one) of a local panel; empty after showing why.
    fn marked_archives(&mut self) -> Vec<PathBuf> {
        if !self.pack_local() {
            return Vec::new();
        }
        let panel = &self.panels[self.active];
        let archives: Vec<PathBuf> = (panel.target_entries().iter())
            .filter(|e| !e.is_dir && Format::detect(Path::new(&e.name)).is_some())
            .map(|e| panel.path().join(&e.name))
            .collect();
        if archives.is_empty() {
            self.mode = Mode::Message(
                "No archive marked (.zip, .tar, .tar.gz, .tar.bz2, .tar.xz, .gz, .bz2, .xz)."
                    .into(),
            );
        }
        archives
    }

    /// Alt+F6: asks the directory the marked archives (else the cursor one) are unpacked into.
    pub(super) fn unpack_open(&mut self) {
        let archives = self.marked_archives();
        if !archives.is_empty() {
            let text = self.pack_dir().to_string_lossy().into_owned();
            self.mode = Mode::Transfer(Op::Unpack, archives, LineEdit::from(text));
        }
    }

    /// Alt+Shift+F6: each marked archive into a new directory next to it, named after the
    /// archive without its ending (`logs.tar.gz` into `logs/`), without asking.
    pub(super) fn unpack_here(&mut self) {
        let archives = self.marked_archives();
        let Some(first) = archives.first() else {
            return;
        };
        let path = first.with_file_name("");
        self.spawn(
            "Unpacking",
            path,
            u64::MAX,
            false,
            move |progress, cancel| {
                Done::Packed(archives.iter().try_for_each(|f| {
                    let stem = Format::stem(f).filter(|s| !s.is_empty());
                    let dest = f.with_file_name(stem.unwrap_or_else(|| "unpacked".into()));
                    Archive::open(f, &AtomicU64::new(0), cancel)?.unpack(&dest, progress, cancel)
                }))
            },
        );
    }

    /// Enter in the pack / unpack prompt: run it in a worker; a relative `text` is in this panel.
    pub(super) fn pack_run(&mut self, op: Op, srcs: Vec<PathBuf>, text: &str) {
        let dest = self.panels[self.active].path().join(text);
        let label = if op == Op::Pack {
            "Packing"
        } else {
            "Unpacking"
        };
        self.spawn(
            label,
            dest.clone(),
            u64::MAX,
            false,
            move |progress, cancel| {
                Done::Packed(if op == Op::Pack {
                    archive::pack(&srcs, &dest, progress, cancel)
                } else {
                    srcs.iter().try_for_each(|f| {
                        Archive::open(f, &AtomicU64::new(0), cancel)?
                            .unpack(&dest, progress, cancel)
                    })
                })
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::app::tests::{key, settle, two_panels, wait, with};
    use crate::app::{Mode, Op};
    use crate::{KeyCode, KeyModifiers};

    #[test]
    fn alt_f5_packs_into_the_other_panel_and_alt_f6_unpacks() {
        let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir(src.path().join("d")).unwrap();
        std::fs::write(src.path().join("d/f.txt"), "f").unwrap();
        let mut app = two_panels(src.path(), dst.path());
        settle(&mut app);
        key(&mut app, KeyCode::Down); // d
        with(&mut app, KeyCode::F(5), KeyModifiers::ALT);
        let Mode::Transfer(Op::Pack, _, l) = &mut app.mode else {
            panic!("no pack prompt");
        };
        let zip = dst.path().join("d.zip");
        assert_eq!(l.text, zip.to_string_lossy());
        l.text = dst.path().join("d.tar.gz").to_string_lossy().into_owned();
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(matches!(app.mode, Mode::Normal), "packing failed");
        let tgz = dst.path().join("d.tar.gz");
        assert!(tgz.is_file());
        // unpack in the other panel back into the first panel's directory, under another name
        app.active = 1;
        settle(&mut app);
        let row = (app.panels[1].entries().iter())
            .position(|e| e.name == "d.tar.gz")
            .unwrap();
        app.panels[1].set_cursor(row);
        with(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        let Mode::Transfer(Op::Unpack, _, l) = &mut app.mode else {
            panic!("no unpack prompt");
        };
        assert_eq!(l.text, src.path().to_string_lossy());
        l.text = src.path().join("out").to_string_lossy().into_owned();
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert_eq!(std::fs::read(src.path().join("out/d/f.txt")).unwrap(), b"f");
        // again: d exists in out, nothing is overwritten, the error is shown
        with(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        let Mode::Transfer(_, _, l) = &mut app.mode else {
            panic!("no unpack prompt");
        };
        l.text = src.path().join("out").to_string_lossy().into_owned();
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(matches!(&app.mode, Mode::Message(m) if m.contains("exists")));
    }

    #[test]
    fn alt_shift_f6_unpacks_into_a_dir_named_after_the_archive() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        std::fs::create_dir(t.join("d")).unwrap();
        std::fs::write(t.join("d/f.txt"), "f").unwrap();
        let (p, c) = Default::default();
        tc_core::archive::pack(&[t.join("d")], &t.join("Logs.TAR.GZ"), &p, &c).unwrap();
        let mut app = two_panels(t, t);
        settle(&mut app);
        let row = (app.panels[0].entries().iter())
            .position(|e| e.name == "Logs.TAR.GZ")
            .unwrap();
        app.panels[0].set_cursor(row);
        with(
            &mut app,
            KeyCode::F(6),
            KeyModifiers::ALT | KeyModifiers::SHIFT,
        );
        wait(&mut app);
        assert!(matches!(app.mode, Mode::Normal), "unpack failed");
        assert_eq!(std::fs::read(t.join("Logs/d/f.txt")).unwrap(), b"f");
        // again: Logs/d exists, nothing overwritten, error shown
        with(
            &mut app,
            KeyCode::F(6),
            KeyModifiers::ALT | KeyModifiers::SHIFT,
        );
        wait(&mut app);
        assert!(matches!(&app.mode, Mode::Message(m) if m.contains("exists")));
    }

    #[test]
    fn alt_f6_needs_an_archive() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("plain.txt"), "").unwrap();
        let mut app = two_panels(tmp.path(), tmp.path());
        settle(&mut app);
        key(&mut app, KeyCode::Down);
        with(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        assert!(matches!(&app.mode, Mode::Message(m) if m.starts_with("No archive")));
    }
}
