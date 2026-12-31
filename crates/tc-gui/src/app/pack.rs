//! Alt+F5 pack dialog (name, type, compression level, folder), Alt+F6 unpack archives;
//! local panels only.

use super::widgets::{edit_key, step_focus};
use super::{App, Done, Mode, Op};
use crate::{KeyCode, KeyEvent};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use tc_core::archive::{self, Archive, Codec, Format, PackOptions};
use tc_core::cmdline::LineEdit;

const LOCAL: &str = "Pack and unpack work on local panels only.";

struct PackType {
    label: &'static str,
    suffix: &'static str,
    format: Format,
    single_file: bool,
}

const ALL_TYPES: [PackType; 8] = [
    PackType {
        label: "zip",
        suffix: ".zip",
        format: Format::Zip,
        single_file: false,
    },
    PackType {
        label: "xz",
        suffix: ".xz",
        format: Format::Single(Codec::Xz),
        single_file: true,
    },
    PackType {
        label: "tar.xz",
        suffix: ".tar.xz",
        format: Format::Tar(Codec::Xz),
        single_file: false,
    },
    PackType {
        label: "tar",
        suffix: ".tar",
        format: Format::Tar(Codec::None),
        single_file: false,
    },
    PackType {
        label: "tar.gz",
        suffix: ".tar.gz",
        format: Format::Tar(Codec::Gz),
        single_file: false,
    },
    PackType {
        label: "tar.bz2",
        suffix: ".tar.bz2",
        format: Format::Tar(Codec::Bz2),
        single_file: false,
    },
    PackType {
        label: "gz",
        suffix: ".gz",
        format: Format::Single(Codec::Gz),
        single_file: true,
    },
    PackType {
        label: "bz2",
        suffix: ".bz2",
        format: Format::Single(Codec::Bz2),
        single_file: true,
    },
];

const fn multi_indices() -> [usize; 5] {
    let mut out = [0; 5];
    let (mut i, mut n) = (0, 0);
    while i < ALL_TYPES.len() {
        if !ALL_TYPES[i].single_file {
            out[n] = i;
            n += 1;
        }
        i += 1;
    }
    out
}

const fn label_array<const N: usize>(indices: &[usize; N]) -> [&'static str; N] {
    let mut out = [""; N];
    let mut i = 0;
    while i < N {
        out[i] = ALL_TYPES[indices[i]].label;
        i += 1;
    }
    out
}

const ALL_INDICES: [usize; 8] = [0, 1, 2, 3, 4, 5, 6, 7];
const MULTI_INDICES: [usize; 5] = multi_indices();
const TYPE_LABELS: [&str; 8] = label_array(&ALL_INDICES);
const MULTI_TYPE_LABELS: [&str; 5] = label_array(&MULTI_INDICES);

const ZIP_LEVEL_LABELS: &[&str] = &["-0 (store)", "-1", "-6 (default)", "-9 (max)"];
const ZIP_LEVEL_VALS: &[u32] = &[0, 1, 6, 9];
const GZ_LEVEL_LABELS: &[&str] = &["-0 (no compression)", "-1", "-6 (default)", "-9 (max)"];
const GZ_LEVEL_VALS: &[u32] = &[0, 1, 6, 9];
const BZ2_LEVEL_LABELS: &[&str] = &["-1", "-6 (default)", "-9"];
const BZ2_LEVEL_VALS: &[u32] = &[1, 6, 9];
const XZ_LEVEL_LABELS: &[&str] = &["-0", "-6 (default)", "-9", "-9e"];
const XZ_LEVEL_VALS: &[u32] = &[0, 6, 9, 9];
const XZ_LEVEL_EXTREME: &[bool] = &[false, false, false, true];

/// (labels, level values, default index) for `f`; `None` when there is no compression.
fn level_table(f: Format) -> Option<(&'static [&'static str], &'static [u32], usize)> {
    match f {
        Format::Zip => Some((ZIP_LEVEL_LABELS, ZIP_LEVEL_VALS, 2)),
        Format::Tar(Codec::Gz) | Format::Single(Codec::Gz) => {
            Some((GZ_LEVEL_LABELS, GZ_LEVEL_VALS, 2))
        }
        Format::Tar(Codec::Bz2) | Format::Single(Codec::Bz2) => {
            Some((BZ2_LEVEL_LABELS, BZ2_LEVEL_VALS, 1))
        }
        Format::Tar(Codec::Xz) | Format::Single(Codec::Xz) => {
            Some((XZ_LEVEL_LABELS, XZ_LEVEL_VALS, 1))
        }
        Format::Tar(Codec::None) | Format::Single(Codec::None) => None,
    }
}

fn default_level_idx_for(f: Format) -> usize {
    level_table(f).map_or(0, |(_, _, d)| d)
}

fn type_indices(single_file: bool) -> &'static [usize] {
    if single_file {
        &ALL_INDICES
    } else {
        &MULTI_INDICES
    }
}

pub(super) fn is_known_pack_suffix(s: &str) -> bool {
    ALL_TYPES.iter().any(|t| t.suffix == s)
}

pub struct PackForm {
    pub name: LineEdit,
    pub folder: LineEdit,
    pub type_idx: usize,
    pub level_idx: usize,
    /// 0 File name, 1 Type, 2 Compression (hidden for `.tar`), 3 Folder.
    pub focus: usize,
    pub error: Option<String>,
    targets: Vec<PathBuf>,
    single_file: bool,
}

impl PackForm {
    pub fn item_count(&self) -> usize {
        self.targets.len()
    }

    pub fn type_labels(&self) -> &'static [&'static str] {
        if self.single_file {
            &TYPE_LABELS
        } else {
            &MULTI_TYPE_LABELS
        }
    }

    pub fn level_labels(&self) -> Option<&'static [&'static str]> {
        level_table(self.format()).map(|(labels, _, _)| labels)
    }

    pub fn suffix(&self) -> &'static str {
        self.type_def().suffix
    }

    /// Text field of focus row, if that row is a text field.
    pub fn line_mut(&mut self) -> Option<&mut LineEdit> {
        match self.focus {
            0 => Some(&mut self.name),
            3 => Some(&mut self.folder),
            _ => None,
        }
    }

    fn indices(&self) -> &'static [usize] {
        if self.single_file {
            &ALL_INDICES
        } else {
            &MULTI_INDICES
        }
    }

    fn type_def(&self) -> &'static PackType {
        let idx = self.indices().get(self.type_idx).copied().unwrap_or(0);
        &ALL_TYPES[idx]
    }

    fn format(&self) -> Format {
        self.type_def().format
    }

    fn default_level_idx(&self) -> usize {
        default_level_idx_for(self.format())
    }

    fn set_type(&mut self, k: usize) {
        if k < self.type_labels().len() {
            self.type_idx = k;
            self.level_idx = self.default_level_idx();
        }
    }

    fn cycle_type(&mut self, delta: usize) {
        let n = self.type_labels().len();
        self.set_type((self.type_idx + delta) % n);
    }

    fn cycle_level(&mut self, delta: usize) {
        if let Some((_, levels, _)) = level_table(self.format()) {
            let n = levels.len();
            self.level_idx = (self.level_idx + delta) % n;
        }
    }

    fn pack_options(&self) -> PackOptions {
        let format = self.format();
        let (level, extreme) = match level_table(format) {
            Some((_, levels, _)) => {
                let idx = self.level_idx.min(levels.len() - 1);
                let is_xz = matches!(format, Format::Tar(Codec::Xz) | Format::Single(Codec::Xz));
                let extreme = is_xz && XZ_LEVEL_EXTREME.get(idx).copied().unwrap_or(false);
                (levels[idx], extreme)
            }
            None => (0, false),
        };
        PackOptions {
            format,
            level,
            extreme,
        }
    }
}

/// What a mouse did in the pack dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackClick {
    Focus(usize),
    CycleType,
    CycleLevel,
    Type(usize),
    Level(usize),
}

fn target_stem(one: &Path, is_dir: bool) -> String {
    let raw = one
        .file_name()
        .map_or_else(|| "archive".into(), OsStr::to_string_lossy);
    if is_dir {
        return raw.into_owned();
    }
    Path::new(raw.as_ref())
        .file_stem()
        .map(OsStr::to_string_lossy)
        .map(std::borrow::Cow::into_owned)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| raw.into_owned())
}

fn initial_type_idx(single_file: bool, remembered: &str) -> usize {
    type_indices(single_file)
        .iter()
        .position(|&i| ALL_TYPES[i].suffix == remembered)
        .unwrap_or(0)
}

fn pack_base(raw: &str) -> Result<String, String> {
    if raw.is_empty() {
        return Err("File name is empty".into());
    }
    if raw.contains('/') || raw.contains('\\') {
        return Err("File name must not contain '/' or '\\'".into());
    }
    let base = match Format::stem(Path::new(raw)) {
        Some(s) => s,
        None => raw.to_owned(),
    };
    if base.is_empty() || base == "." || base == ".." {
        return Err("File name is empty".into());
    }
    Ok(base)
}

fn cycle_delta(len: usize, code: KeyCode) -> Option<usize> {
    match code {
        KeyCode::Char(' ') | KeyCode::Right => Some(1),
        KeyCode::Left => Some(len - 1),
        _ => None,
    }
}

fn pack_field_key(form: &mut PackForm, key: KeyEvent) {
    match form.focus {
        1 => {
            if let Some(d) = cycle_delta(form.type_labels().len(), key.code) {
                form.cycle_type(d);
            }
        }
        2 if form.level_labels().is_some() => {
            if let Some(labels) = form.level_labels()
                && let Some(d) = cycle_delta(labels.len(), key.code)
            {
                form.cycle_level(d);
            }
        }
        _ => {
            if let Some(l) = form.line_mut() {
                edit_key(l, key);
            }
        }
    }
    form.error = None;
}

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

    /// Alt+F5: open the pack dialog for the marked entries (else the cursor entry).
    pub(super) fn pack_open(&mut self) {
        if !self.pack_local() {
            return;
        }
        let panel = &self.panels[self.active];
        let targets = panel.targets();
        let Some(first) = targets.first() else { return };
        let meta = std::fs::symlink_metadata(first).ok();
        let is_file = meta.as_ref().is_some_and(std::fs::Metadata::is_file);
        let is_dir = meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
        let single_file = targets.len() == 1 && is_file;
        let name = if targets.len() == 1 {
            target_stem(first, is_dir)
        } else {
            panel
                .path()
                .file_name()
                .map_or_else(|| "archive".into(), OsStr::to_string_lossy)
                .into_owned()
        };
        let type_idx = initial_type_idx(single_file, &self.pack_format);
        let format = ALL_TYPES[type_indices(single_file)[type_idx]].format;
        let level_idx = default_level_idx_for(format);
        let folder = LineEdit::from(self.pack_dir().to_string_lossy().into_owned());
        self.mode = Mode::Pack(Box::new(PackForm {
            name: LineEdit::from(name),
            folder,
            type_idx,
            level_idx,
            focus: 0,
            error: None,
            targets,
            single_file,
        }));
    }

    pub(super) fn pack_key(&mut self, key: KeyEvent, mut form: Box<PackForm>) {
        match key.code {
            KeyCode::Esc | KeyCode::F(10) => return,
            KeyCode::Enter => {
                if let Err(msg) = self.pack_confirm(&form) {
                    form.error = Some(msg);
                    self.mode = Mode::Pack(form);
                }
                return;
            }
            KeyCode::Tab | KeyCode::Down => {
                let hide_level = form.level_labels().is_none();
                form.focus = step_focus(0..4, form.focus, 1, |i| i == 2 && hide_level);
            }
            KeyCode::BackTab | KeyCode::Up => {
                let hide_level = form.level_labels().is_none();
                form.focus = step_focus(0..4, form.focus, -1, |i| i == 2 && hide_level);
            }
            _ => pack_field_key(&mut form, key),
        }
        self.mode = Mode::Pack(form);
    }

    /// Mouse action in the pack dialog.
    pub fn pack_click(&mut self, click: PackClick) {
        let Mode::Pack(form) = &mut self.mode else {
            return;
        };
        match click {
            PackClick::Focus(r) => {
                if r < 4 && (r != 2 || form.level_labels().is_some()) {
                    form.focus = r;
                }
            }
            PackClick::CycleType => {
                form.focus = 1;
                form.cycle_type(1);
                form.error = None;
            }
            PackClick::CycleLevel => {
                if form.level_labels().is_some() {
                    form.focus = 2;
                    form.cycle_level(1);
                    form.error = None;
                }
            }
            PackClick::Type(k) => {
                if k < form.type_labels().len() {
                    form.focus = 1;
                    if k != form.type_idx {
                        form.type_idx = k;
                        form.level_idx = form.default_level_idx();
                    }
                    form.error = None;
                }
            }
            PackClick::Level(k) => {
                if let Some(labels) = form.level_labels()
                    && k < labels.len()
                {
                    form.focus = 2;
                    form.level_idx = k;
                    form.error = None;
                }
            }
        }
    }

    fn pack_confirm(&mut self, form: &PackForm) -> Result<(), String> {
        let base = pack_base(&form.name.text)?;
        let ft = form.folder.text.as_str();
        if ft.is_empty() {
            return Err("Folder is empty".into());
        }
        let dest_dir = self.panels[self.active].path().join(ft);
        if !dest_dir.is_dir() {
            return Err(format!(
                "Folder is not an existing local directory: {}",
                dest_dir.display()
            ));
        }
        let mut fname = OsString::from(base);
        fname.push(form.suffix());
        let dest = dest_dir.join(fname);
        if std::fs::symlink_metadata(&dest).is_ok() {
            return Err(format!("{} exists", dest.display()));
        }
        let suffix = form.suffix();
        let opts = form.pack_options();
        let srcs = form.targets.clone();
        self.remember_pack_format(suffix);
        self.spawn(
            "Packing",
            dest.clone(),
            u64::MAX,
            false,
            move |progress, cancel| {
                Done::Packed(archive::pack(&srcs, &dest, opts, progress, cancel))
            },
        );
        Ok(())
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

    /// Enter in the unpack prompt: unpack in a worker; a relative `text` is in this panel.
    pub(super) fn unpack_run(&mut self, srcs: Vec<PathBuf>, text: &str) {
        let dest = self.panels[self.active].path().join(text);
        self.spawn(
            "Unpacking",
            dest.clone(),
            u64::MAX,
            false,
            move |progress, cancel| {
                Done::Packed(srcs.iter().try_for_each(|f| {
                    Archive::open(f, &AtomicU64::new(0), cancel)?.unpack(&dest, progress, cancel)
                }))
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{ALL_TYPES, MULTI_TYPE_LABELS, PackClick, PackForm, TYPE_LABELS};
    use crate::app::tests::{key, settle, two_panels, wait, with};
    use crate::app::{App, Mode, Op};
    use crate::{KeyCode, KeyModifiers};
    use std::path::Path;
    use tc_core::archive::{Archive, Codec, Format, PackOptions};

    fn form(app: &App) -> &PackForm {
        match &app.mode {
            Mode::Pack(f) => f,
            _ => panic!("expected Mode::Pack"),
        }
    }

    fn form_mut(app: &mut App) -> &mut PackForm {
        match &mut app.mode {
            Mode::Pack(f) => f,
            _ => panic!("expected Mode::Pack"),
        }
    }

    fn alt_f5(app: &mut App) {
        if matches!(app.mode, Mode::Pack(_)) {
            key(app, KeyCode::Esc);
        }
        with(app, KeyCode::F(5), KeyModifiers::ALT);
        assert!(
            matches!(app.mode, Mode::Pack(_)),
            "Alt+F5 did not open pack"
        );
    }

    fn cursor_on(app: &mut App, name: &str) {
        app.panels[app.active].reload().unwrap();
        settle(app);
        let row = app.panels[app.active]
            .entries()
            .iter()
            .position(|e| e.name == name)
            .unwrap();
        app.panels[app.active].set_cursor(row);
    }

    fn type_index(app: &App, suffix: &str) -> usize {
        let f = form(app);
        let t = ALL_TYPES.iter().find(|t| t.suffix == suffix).unwrap();
        f.type_labels().iter().position(|l| *l == t.label).unwrap()
    }

    fn extract_one(file: &Path) -> Vec<u8> {
        let (p, c) = Default::default();
        let a = Archive::open(file, &p, &c).unwrap();
        let inner = a.items[0].path.clone();
        let (_t, f) = a.extract_temp(&inner, u64::MAX, &p, &c).unwrap();
        std::fs::read(f).unwrap()
    }

    #[test]
    fn type_tables_labels_and_defaults_are_consistent() {
        assert_eq!(
            TYPE_LABELS,
            [
                "zip", "xz", "tar.xz", "tar", "tar.gz", "tar.bz2", "gz", "bz2"
            ]
        );
        assert_eq!(
            MULTI_TYPE_LABELS,
            ["zip", "tar.xz", "tar", "tar.gz", "tar.bz2"]
        );
        for (i, t) in ALL_TYPES.iter().enumerate() {
            assert_eq!(TYPE_LABELS[i], t.label);
            assert_eq!(t.single_file, matches!(t.format, Format::Single(_)));
        }

        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("d")).unwrap();
        std::fs::write(tmp.path().join("report.txt"), "x").unwrap();
        let mut app = two_panels(tmp.path(), tmp.path());
        settle(&mut app);
        cursor_on(&mut app, "d");
        alt_f5(&mut app);
        assert_eq!(form(&app).type_labels(), MULTI_TYPE_LABELS);
        assert_eq!(form(&app).suffix(), ".zip");
        assert_eq!(form(&app).level_idx, 2);
        assert_eq!(
            form(&app).level_labels().unwrap(),
            ["-0 (store)", "-1", "-6 (default)", "-9 (max)"]
        );

        let multi_cases: [(usize, &str, Option<usize>, &[&str]); 5] = [
            (
                0,
                ".zip",
                Some(2),
                &["-0 (store)", "-1", "-6 (default)", "-9 (max)"],
            ),
            (1, ".tar.xz", Some(1), &["-0", "-6 (default)", "-9", "-9e"]),
            (2, ".tar", None, &[]),
            (
                3,
                ".tar.gz",
                Some(2),
                &["-0 (no compression)", "-1", "-6 (default)", "-9 (max)"],
            ),
            (4, ".tar.bz2", Some(1), &["-1", "-6 (default)", "-9"]),
        ];
        for (idx, suffix, def, labels) in multi_cases {
            app.pack_click(PackClick::Type(idx));
            let f = form(&app);
            assert_eq!(f.suffix(), suffix);
            assert_eq!(
                f.level_labels(),
                if def.is_some() { Some(labels) } else { None }
            );
            assert_eq!(f.level_idx, def.unwrap_or(0));
            assert_eq!(form(&app).focus, 1);
            if let Some(d) = def {
                assert!(f.level_labels().unwrap()[d].contains("(default)"));
            }
        }

        // bz2 has no level 0: default index 1; changing level then re-picking same type keeps it
        app.pack_click(PackClick::Type(4));
        app.pack_click(PackClick::Level(2));
        assert_eq!(form(&app).level_idx, 2);
        app.pack_click(PackClick::Type(4));
        assert_eq!(form(&app).level_idx, 2, "same type pick reset level");
        app.pack_click(PackClick::Type(0));
        assert_eq!(form(&app).level_idx, 2);
        app.pack_click(PackClick::Level(0));
        app.pack_click(PackClick::Type(1));
        assert_eq!(form(&app).level_idx, 1, "type switch did not reset level");

        // single regular file: all 8 types; xz default index 1, gz 2, bz2 1
        std::fs::write(tmp.path().join("report.txt"), "x").unwrap();
        cursor_on(&mut app, "report.txt");
        alt_f5(&mut app);
        assert_eq!(form(&app).type_labels(), TYPE_LABELS);
        for (suffix, want_default) in [(".xz", 1), (".gz", 2), (".bz2", 1)] {
            app.pack_click(PackClick::Type(type_index(&app, suffix)));
            assert_eq!(form(&app).level_idx, want_default, "{suffix}");
            assert_eq!(form(&app).name.text, "report");
        }

        // two marked files: single-file types hidden again
        key(&mut app, KeyCode::Esc);
        cursor_on(&mut app, "d");
        key(&mut app, KeyCode::Insert);
        cursor_on(&mut app, "report.txt");
        key(&mut app, KeyCode::Insert);
        alt_f5(&mut app);
        assert_eq!(form(&app).type_labels(), MULTI_TYPE_LABELS);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_alone_hides_single_file_types() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.txt"), "x").unwrap();
        std::os::unix::fs::symlink("a.txt", tmp.path().join("lnk")).unwrap();
        let mut app = two_panels(tmp.path(), tmp.path());
        settle(&mut app);
        cursor_on(&mut app, "lnk");
        alt_f5(&mut app);
        assert_eq!(form(&app).type_labels(), MULTI_TYPE_LABELS);
    }

    #[test]
    fn alt_f5_opens_pack_form_and_packs_default_zip_then_alt_f6_unpacks() {
        let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir(src.path().join("d")).unwrap();
        std::fs::write(src.path().join("d/f.txt"), "f").unwrap();
        let mut app = two_panels(src.path(), dst.path());
        settle(&mut app);
        cursor_on(&mut app, "d");
        alt_f5(&mut app);
        assert_eq!(form(&app).name.text, "d");
        assert_eq!(form(&app).folder.text, dst.path().to_string_lossy());
        assert_eq!(form(&app).suffix(), ".zip");
        assert_eq!(form(&app).focus, 0);
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(matches!(app.mode, Mode::Normal), "packing failed");
        assert!(dst.path().join("d.zip").is_file());

        // unpack in the other panel back into the first panel's directory, under another name
        app.active = 1;
        settle(&mut app);
        cursor_on(&mut app, "d.zip");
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
    fn single_file_xz_keeps_stem_and_roundtrips() {
        let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let data = b"hello xz single stream, no tar header";
        std::fs::write(src.path().join("report.txt"), data).unwrap();
        std::fs::write(src.path().join(".gitignore"), b"target\n").unwrap();
        let mut app = two_panels(src.path(), dst.path());
        settle(&mut app);
        cursor_on(&mut app, "report.txt");
        alt_f5(&mut app);
        assert_eq!(form(&app).name.text, "report");
        assert_eq!(form(&app).suffix(), ".zip");
        app.pack_click(PackClick::Type(type_index(&app, ".xz")));
        assert_eq!(form(&app).name.text, "report");
        assert_eq!(form(&app).suffix(), ".xz");
        assert_eq!(form(&app).level_idx, 1);
        assert_eq!(form(&app).level_labels().unwrap()[1], "-6 (default)");
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(matches!(app.mode, Mode::Normal));
        let xz = dst.path().join("report.xz");
        assert!(xz.is_file());
        assert_eq!(extract_one(&xz), data);

        // dotted dir name is not stripped; dotfile stem kept
        std::fs::create_dir(src.path().join("a.b")).unwrap();
        settle(&mut app);
        cursor_on(&mut app, "a.b");
        alt_f5(&mut app);
        assert_eq!(form(&app).name.text, "a.b");
        key(&mut app, KeyCode::Esc);
        cursor_on(&mut app, ".gitignore");
        alt_f5(&mut app);
        assert_eq!(form(&app).name.text, ".gitignore");

        // xz -9e (level_idx 3) roundtrips
        app.pack_click(PackClick::Type(type_index(&app, ".xz")));
        app.pack_click(PackClick::Level(3));
        assert_eq!(form(&app).level_idx, 3);
        app.pack_click(PackClick::Focus(0));
        app.set_line(".gitignore-9e".into(), 0);
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert_eq!(
            extract_one(&dst.path().join(".gitignore-9e.xz")),
            b"target\n"
        );
    }

    #[test]
    fn typed_suffix_stripped_once_and_format_follows_choice() {
        let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(src.path().join("report.txt"), "content").unwrap();
        let mut app = two_panels(src.path(), dst.path());
        settle(&mut app);
        cursor_on(&mut app, "report.txt");
        alt_f5(&mut app);
        app.set_line("my.tar.gz".into(), 0);
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(matches!(app.mode, Mode::Normal));
        let my_zip = dst.path().join("my.zip");
        assert!(my_zip.is_file(), "expected my.zip");
        assert!(!dst.path().join("my.tar.gz.zip").exists());
        assert_eq!(extract_one(&my_zip), b"content");

        // .tar stripped from typed name, then .gz appended; format Single(Gz) from choice
        alt_f5(&mut app);
        app.pack_click(PackClick::Type(type_index(&app, ".gz")));
        app.pack_click(PackClick::Focus(0));
        app.set_line("foo.tar".into(), 0);
        assert_eq!(form(&app).pack_options().format, Format::Single(Codec::Gz));
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        let foo_gz = dst.path().join("foo.gz");
        assert!(foo_gz.is_file());
        assert_eq!(extract_one(&foo_gz), b"content");
    }

    #[test]
    fn remembered_format_fallback_and_update() {
        let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir(src.path().join("d")).unwrap();
        let mut app = two_panels(src.path(), dst.path());
        app.pack_format = ".gz".into();
        settle(&mut app);
        cursor_on(&mut app, "d");
        alt_f5(&mut app);
        assert_eq!(form(&app).suffix(), ".zip");
        assert_eq!(form(&app).type_idx, 0);
        assert_eq!(app.pack_format, ".gz", "fallback overwrote remembered type");

        app.pack_click(PackClick::Type(type_index(&app, ".tar.xz")));
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert_eq!(app.pack_format, ".tar.xz");
        assert!(dst.path().join("d.tar.xz").is_file());

        // next Alt+F5 preselects remembered .tar.xz
        alt_f5(&mut app);
        assert_eq!(form(&app).suffix(), ".tar.xz");
        assert_eq!(form(&app).level_idx, 1);
    }

    #[test]
    fn invalid_input_stays_in_dialog_with_error_and_writes_nothing() {
        let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir(src.path().join("d")).unwrap();
        std::fs::write(dst.path().join("keep.zip"), "mine").unwrap();
        let mut app = two_panels(src.path(), dst.path());
        settle(&mut app);
        cursor_on(&mut app, "d");
        alt_f5(&mut app);
        for bad in ["", ".", "..", "../evil.zip", "a\\b", ".zip", "sub/name.tar"] {
            app.set_line(bad.into(), bad.len());
            key(&mut app, KeyCode::Enter);
            assert!(
                matches!(&app.mode, Mode::Pack(f) if f.error.is_some()),
                "accepted {bad:?}"
            );
        }
        // empty and nonexistent folders refused
        for bad_dir in ["", src.path().join("nope").to_string_lossy().as_ref()] {
            app.set_line("ok".into(), 0);
            app.pack_click(PackClick::Focus(3));
            app.set_line(bad_dir.into(), 0);
            key(&mut app, KeyCode::Enter);
            assert!(matches!(&app.mode, Mode::Pack(f) if f.error.is_some()));
        }
        assert_eq!(std::fs::read_dir(dst.path()).unwrap().count(), 1);
        assert_eq!(app.pack_format, ".zip");

        // existing target: error mentions exists, file untouched, remembered format untouched
        std::fs::write(dst.path().join("d.tar.xz"), "old").unwrap();
        app.pack_click(PackClick::Focus(0));
        app.set_line("d".into(), 1);
        app.pack_click(PackClick::Focus(3));
        app.set_line(dst.path().to_string_lossy().into_owned(), 0);
        app.pack_click(PackClick::Type(type_index(&app, ".tar.xz")));
        key(&mut app, KeyCode::Enter);
        assert!(
            matches!(&app.mode, Mode::Pack(f) if f.error.as_deref().is_some_and(|e| e.contains("exists")))
        );
        assert_eq!(std::fs::read(dst.path().join("d.tar.xz")).unwrap(), b"old");
        assert_eq!(app.pack_format, ".zip");
    }

    #[test]
    fn keyboard_focus_cycles_levels_and_close_keys() {
        let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir(src.path().join("d")).unwrap();
        let mut app = two_panels(src.path(), dst.path());
        settle(&mut app);
        cursor_on(&mut app, "d");
        alt_f5(&mut app);

        // pick tar: Level row hidden, Tab skips it both ways
        app.pack_click(PackClick::Type(2));
        assert_eq!(form(&app).suffix(), ".tar");
        app.pack_click(PackClick::Focus(2)); // hidden row cannot be focused
        assert_eq!(form(&app).focus, 1);
        key(&mut app, KeyCode::Tab);
        assert_eq!(form(&app).focus, 3);
        key(&mut app, KeyCode::Up);
        assert_eq!(form(&app).focus, 1);
        key(&mut app, KeyCode::Tab);
        assert_eq!(form(&app).focus, 3);
        key(&mut app, KeyCode::BackTab);
        assert_eq!(form(&app).focus, 1);

        // Left on Type wraps to last type (tar.bz2, 5 items: index 4)
        app.pack_click(PackClick::Type(0));
        assert_eq!(form(&app).suffix(), ".zip");
        key(&mut app, KeyCode::Left);
        assert_eq!(form(&app).suffix(), ".tar.bz2");
        assert_eq!(form(&app).level_idx, 1);
        key(&mut app, KeyCode::Right);
        assert_eq!(form(&app).suffix(), ".zip");
        key(&mut app, KeyCode::Char(' '));
        assert_eq!(form(&app).suffix(), ".tar.xz");

        // Tab to Level: Right and Space advance, Left goes back (wraps)
        key(&mut app, KeyCode::Tab);
        assert_eq!(form(&app).focus, 2);
        assert_eq!(form(&app).level_idx, 1);
        key(&mut app, KeyCode::Right);
        assert_eq!(form(&app).level_idx, 2);
        key(&mut app, KeyCode::Right);
        assert_eq!(form(&app).level_idx, 3); // -9e
        assert!(form(&app).pack_options().extreme);
        key(&mut app, KeyCode::Char(' '));
        assert_eq!(form(&app).level_idx, 0); // wrapped
        key(&mut app, KeyCode::Left);
        assert_eq!(form(&app).level_idx, 3); // wrapped back

        // Esc and F10 close without touching remembered format
        key(&mut app, KeyCode::Esc);
        assert!(matches!(app.mode, Mode::Normal));
        assert_eq!(app.pack_format, ".zip");
        alt_f5(&mut app);
        key(&mut app, KeyCode::F(10));
        assert!(matches!(app.mode, Mode::Normal));

        // dropdown Type selection via PackClick, and Level(k)
        alt_f5(&mut app);
        app.pack_click(PackClick::Type(1));
        assert_eq!(form(&app).focus, 1);
        app.pack_click(PackClick::Level(3));
        assert_eq!(form(&app).focus, 2);
        assert_eq!(form(&app).level_idx, 3);
        app.pack_click(PackClick::CycleType); // .tar.xz -> .tar (no Level row)
        assert_eq!(form(&app).suffix(), ".tar");
        assert_eq!(form(&app).focus, 1);
        assert_eq!(form(&app).level_idx, form(&app).default_level_idx());
        app.pack_click(PackClick::CycleLevel); // ignored on .tar
        assert_eq!(form(&app).focus, 1);
        app.pack_click(PackClick::CycleType); // .tar -> .tar.gz
        app.pack_click(PackClick::CycleLevel);
        assert_eq!(form(&app).focus, 2);
    }

    #[test]
    fn set_line_and_paste_reach_focused_text_fields() {
        let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(src.path().join("report.txt"), "x").unwrap();
        let mut app = two_panels(src.path(), dst.path());
        settle(&mut app);
        cursor_on(&mut app, "report.txt");
        alt_f5(&mut app);

        form_mut(&mut app).error = Some("old error".into());
        app.set_line("typed".into(), 5);
        assert_eq!(form(&app).name.text, "typed");
        assert_eq!(form(&app).error, None, "Null key did not clear error");

        app.pack_click(PackClick::Focus(3));
        app.set_line("/tmp/abc".into(), 8);
        assert_eq!(form(&app).folder.text, "/tmp/abc");
        assert_eq!(form(&app).name.text, "typed");

        // on Type row neither text field is editable; paste does not fall into list filter
        app.pack_click(PackClick::Focus(1));
        app.set_line("ignored".into(), 0);
        app.on_paste("ignored".into());
        assert_eq!(form(&app).name.text, "typed");
        assert_eq!(form(&app).folder.text, "/tmp/abc");
        assert!(!app.list_filter.editing && app.list_filter.line.text.is_empty());

        app.pack_click(PackClick::Focus(0));
        app.on_paste("abc".into());
        assert_eq!(form(&app).name.text, "typedabc");
        app.pack_click(PackClick::Focus(3));
        app.on_paste("def".into());
        assert_eq!(form(&app).folder.text, "/tmp/abcdef");
    }

    #[test]
    fn alt_shift_f6_unpacks_into_a_dir_named_after_the_archive() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        std::fs::create_dir(t.join("d")).unwrap();
        std::fs::write(t.join("d/f.txt"), "f").unwrap();
        let (p, c) = Default::default();
        tc_core::archive::pack(
            &[t.join("d")],
            &t.join("Logs.TAR.GZ"),
            PackOptions {
                format: Format::Tar(Codec::Gz),
                ..PackOptions::default()
            },
            &p,
            &c,
        )
        .unwrap();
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
