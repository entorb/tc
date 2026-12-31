//! Alt+F5 pack dialog (name, type, folder, compression level, age encryption, key), Alt+F6
//! unpack archives; local panels only.

use super::widgets::{edit_key, masked_view, step_focus};
use super::{
    AgeKeyPurpose, App, Done, Mode, Op, PasswordPurpose, history_step, is_age_path, is_pw_path,
};
use crate::{KeyCode, KeyEvent, KeyModifiers};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use tc_core::archive::{self, Codec, Format, PackOptions};
use tc_core::cmdline::LineEdit;

const LOCAL: &str = "Pack and unpack work on local panels only.";

struct PackType {
    label: &'static str,
    suffix: &'static str,
    format: Format,
    single_file: bool,
}

const ALL_TYPES: [PackType; 10] = [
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
    PackType {
        label: "none",
        suffix: "",
        format: Format::Single(Codec::None),
        single_file: true,
    },
    PackType {
        label: "7z",
        suffix: ".7z",
        format: Format::SevenZ,
        single_file: false,
    },
];

const fn multi_indices() -> [usize; 6] {
    let mut out = [0; 6];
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

const ALL_INDICES: [usize; 9] = [0, 1, 2, 3, 4, 5, 6, 7, 9];
const MULTI_INDICES: [usize; 6] = multi_indices();
const PW_INDICES: [usize; 2] = [0, 9]; // zip, 7z (password-capable formats)
const AGE_MULTI_INDICES: [usize; 2] = [4, 2]; // tar.gz, tar.xz
const AGE_SINGLE_INDICES: [usize; 3] = [4, 2, 8]; // tar.gz, tar.xz, none
const TYPE_LABELS: [&str; 9] = label_array(&ALL_INDICES);
const MULTI_TYPE_LABELS: [&str; 6] = label_array(&MULTI_INDICES);
const PW_TYPE_LABELS: [&str; 2] = label_array(&PW_INDICES);
const AGE_MULTI_TYPE_LABELS: [&str; 2] = label_array(&AGE_MULTI_INDICES);
const AGE_SINGLE_TYPE_LABELS: [&str; 3] = label_array(&AGE_SINGLE_INDICES);

const ZIP_LEVEL_LABELS: &[&str] = &["-0 (store)", "-1", "-6 (default)", "-9 (max)"];
const ZIP_LEVEL_VALS: &[u32] = &[0, 1, 6, 9];
const SEVENZ_LEVEL_LABELS: &[&str] = &["-1 (fast)", "-5", "-6 (default)", "-9 (max)"];
const SEVENZ_LEVEL_VALS: &[u32] = &[1, 5, 6, 9];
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
        Format::SevenZ => Some((SEVENZ_LEVEL_LABELS, SEVENZ_LEVEL_VALS, 2)),
        Format::Tar(Codec::Gz) | Format::Single(Codec::Gz) | Format::TarAge(Codec::Gz) => {
            Some((GZ_LEVEL_LABELS, GZ_LEVEL_VALS, 2))
        }
        Format::Tar(Codec::Bz2) | Format::Single(Codec::Bz2) | Format::TarAge(Codec::Bz2) => {
            Some((BZ2_LEVEL_LABELS, BZ2_LEVEL_VALS, 1))
        }
        Format::Tar(Codec::Xz) | Format::Single(Codec::Xz) | Format::TarAge(Codec::Xz) => {
            Some((XZ_LEVEL_LABELS, XZ_LEVEL_VALS, 1))
        }
        Format::Tar(Codec::None)
        | Format::Single(Codec::None)
        | Format::TarAge(Codec::None)
        | Format::SingleAge
        | Format::Tar(Codec::Zst | Codec::Lz4 | Codec::Br)
        | Format::TarAge(Codec::Zst | Codec::Lz4 | Codec::Br)
        | Format::Single(Codec::Zst | Codec::Lz4 | Codec::Br)
        | Format::Rar
        | Format::Cab
        | Format::Deb
        | Format::Rpm => None,
    }
}

fn default_level_idx_for(f: Format) -> usize {
    level_table(f).map_or(0, |(_, _, d)| d)
}

fn type_indices(single_file: bool, age: bool, password: bool) -> &'static [usize] {
    if password {
        return &PW_INDICES;
    }
    match (single_file, age) {
        (true, false) => &ALL_INDICES,
        (false, false) => &MULTI_INDICES,
        (true, true) => &AGE_SINGLE_INDICES,
        (false, true) => &AGE_MULTI_INDICES,
    }
}

pub(super) fn is_known_pack_suffix(s: &str) -> bool {
    !s.is_empty() && ALL_TYPES.iter().any(|t| t.suffix == s)
}

#[derive(Clone)]
pub struct PackForm {
    pub name: LineEdit,
    pub folder: LineEdit,
    pub type_idx: usize,
    pub level_idx: usize,
    /// 0 File name, 1 Type, 2 Folder, 3 Compression (hidden for `tar` and age `none`),
    /// 4 Encrypt with password, 5 Password (only when `password`),
    /// 6 Encrypt with age, 7 Public key (only when `age`).
    pub focus: usize,
    pub password: bool,
    pub password_text: LineEdit,
    pub age: bool,
    pub pub_key: LineEdit,
    /// Recent public key paths, newest first (snapshot for Ctrl+Up/Down and the dropdown).
    pub pub_hist: Vec<PathBuf>,
    pub error: Option<String>,
    /// Exact path from picker / history / prefill (`pub_key` shows its lossy text). Used while
    /// `pub_key.text == pub_key_display`; once the user edits the text, the text is the path.
    pub_key_path: PathBuf,
    pub_key_display: String,
    targets: Vec<PathBuf>,
    single_file: bool,
    auto_stem: String,
    full_name: String,
}

impl PackForm {
    pub fn item_count(&self) -> usize {
        self.targets.len()
    }

    pub fn type_labels(&self) -> &'static [&'static str] {
        if self.password {
            return &PW_TYPE_LABELS;
        }
        match (self.single_file, self.age) {
            (true, false) => &TYPE_LABELS,
            (false, false) => &MULTI_TYPE_LABELS,
            (true, true) => &AGE_SINGLE_TYPE_LABELS,
            (false, true) => &AGE_MULTI_TYPE_LABELS,
        }
    }

    pub fn level_labels(&self) -> Option<&'static [&'static str]> {
        level_table(self.format()).map(|(labels, _, _)| labels)
    }

    pub fn suffix(&self) -> &'static str {
        if self.age {
            return match self.format() {
                Format::Tar(Codec::Xz) => ".tar.xz.age",
                Format::Single(_) => ".age",
                _ => ".tar.gz.age",
            };
        }
        self.type_def().suffix
    }

    /// Text field of focus row, if that row is a visible text field.
    pub fn line_mut(&mut self) -> Option<&mut LineEdit> {
        match self.focus {
            0 => Some(&mut self.name),
            2 => Some(&mut self.folder),
            5 if self.password => {
                self.password_text.secret = true;
                Some(&mut self.password_text)
            }
            7 if self.age => Some(&mut self.pub_key),
            _ => None,
        }
    }

    /// Stars-only copy for `draw` (password never goes into the widget).
    pub fn password_view(&self) -> LineEdit {
        masked_view(&self.password_text)
    }

    /// Masked password row currently has focus (draw drops stray `field_active` then).
    pub fn password_focused(&self) -> bool {
        self.password && self.focus == 5
    }

    pub(super) fn pub_key_source(&self) -> PathBuf {
        if self.pub_key.text == self.pub_key_display {
            self.pub_key_path.clone()
        } else {
            PathBuf::from(&self.pub_key.text)
        }
    }

    pub(super) fn set_pub_key_path(&mut self, path: PathBuf) {
        let display = path.to_string_lossy().into_owned();
        self.pub_key = LineEdit::from(display.clone());
        self.pub_key_display = display;
        self.pub_key_path = path;
        self.error = None;
    }

    fn row_hidden(&self, i: usize) -> bool {
        (i == 3 && self.level_labels().is_none())
            || (i == 5 && !self.password)
            || (i == 7 && !self.age)
    }

    fn indices(&self) -> &'static [usize] {
        type_indices(self.single_file, self.age, self.password)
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
            let was_none = self.is_none_age();
            self.type_idx = k;
            self.level_idx = self.default_level_idx();
            self.sync_auto_name(was_none, self.is_none_age());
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

    fn is_none_age(&self) -> bool {
        self.age && self.format() == Format::Single(Codec::None)
    }

    fn remembered_suffix(&self) -> &'static str {
        let s = self.type_def().suffix;
        if s.is_empty() { ".zip" } else { s }
    }

    /// `none` + age stores the raw file: its auto name is `report.txt`, target `report.txt.age`;
    /// other types strip to the stem. Manual names are left alone.
    fn sync_auto_name(&mut self, was_none: bool, now_none: bool) {
        if self.full_name == self.auto_stem || self.full_name.is_empty() {
            return;
        }
        if !was_none && now_none && self.name.text == self.auto_stem {
            self.name = LineEdit::from(self.full_name.clone());
        } else if was_none && !now_none && self.name.text == self.full_name {
            self.name = LineEdit::from(self.auto_stem.clone());
        }
    }

    pub(super) fn set_age(&mut self, on: bool) {
        let was_none = self.is_none_age();
        let prev_all = self.indices().get(self.type_idx).copied();
        let target_all = match self.format() {
            Format::Tar(Codec::Gz) => 4,
            Format::Tar(Codec::Xz) => 2,
            Format::Single(Codec::None) if on && self.single_file => 8,
            _ if on => 4,
            _ => 0,
        };
        self.age = on;
        if on {
            self.password = false;
        }
        self.type_idx = self
            .indices()
            .iter()
            .position(|&i| i == target_all)
            .unwrap_or(0);
        if prev_all != Some(target_all) {
            self.level_idx = self.default_level_idx();
        }
        if (self.focus == 7 && !on) || (self.focus == 5 && on) {
            self.focus = 6;
        }
        self.sync_auto_name(was_none, self.is_none_age());
        self.error = None;
    }

    pub(super) fn set_password(&mut self, on: bool) {
        let was_none = self.is_none_age();
        let prev_all = self.indices().get(self.type_idx).copied();
        self.password = on;
        if on {
            self.age = false;
        }
        self.type_idx = prev_all
            .and_then(|all| self.indices().iter().position(|&i| i == all))
            .unwrap_or(0);
        if self.indices().get(self.type_idx).copied() != prev_all {
            self.level_idx = self.default_level_idx();
        }
        if (self.focus == 5 && !on) || (self.focus == 7 && on) {
            self.focus = 4;
        }
        self.sync_auto_name(was_none, self.is_none_age());
        self.error = None;
    }

    fn step_pub_history(&mut self, older: bool) {
        if let Some(p) = history_step(&self.pub_hist, &self.pub_key_source(), older) {
            self.set_pub_key_path(p);
        }
        self.error = None;
    }

    pub(super) fn pack_options(&self) -> PackOptions {
        let inner = self.format();
        let (level, extreme) = match level_table(inner) {
            Some((_, levels, _)) => {
                let idx = self.level_idx.min(levels.len() - 1);
                let is_xz = matches!(inner, Format::Tar(Codec::Xz) | Format::Single(Codec::Xz));
                let extreme = is_xz && XZ_LEVEL_EXTREME.get(idx).copied().unwrap_or(false);
                (levels[idx], extreme)
            }
            None => (0, false),
        };
        let format = if self.age {
            match inner {
                Format::Tar(c) => Format::TarAge(c),
                _ => Format::SingleAge,
            }
        } else {
            inner
        };
        PackOptions {
            format,
            level,
            extreme,
            age_pub: if self.age {
                Some(self.pub_key_source())
            } else {
                None
            },
            password: if self.password {
                Some(self.password_text.text.as_bytes().to_vec())
            } else {
                None
            },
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
    Password(bool),
    TogglePassword,
    Age(bool),
    ToggleAge,
    BrowseKey,
    PickPubHistory(usize),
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
    type_indices(single_file, false, false)
        .iter()
        .position(|&i| ALL_TYPES[i].suffix == remembered)
        .unwrap_or(0)
}

/// Base name before the chosen suffix is appended. Age `none` keeps full source names like
/// `backup.zip` (only strips a typed `.age`); other types strip one archive ending.
fn pack_base(raw: &str, none_age: bool) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("File name is empty".into());
    }
    if raw.contains('/') || raw.contains('\\') {
        return Err("File name must not contain '/' or '\\'".into());
    }
    let base = if none_age {
        raw.strip_suffix(".age").unwrap_or(raw).to_owned()
    } else {
        match Format::stem(Path::new(raw)) {
            Some(s) => s,
            None => raw.to_owned(),
        }
    };
    let base = base.trim();
    if base.is_empty() || base == "." || base == ".." {
        return Err("File name is empty".into());
    }
    Ok(base.to_owned())
}

fn cycle_delta(len: usize, code: KeyCode) -> Option<usize> {
    match code {
        KeyCode::Char(' ') | KeyCode::Right => Some(1),
        KeyCode::Left => Some(len - 1),
        _ => None,
    }
}

fn pack_field_key(form: &mut PackForm, key: KeyEvent) {
    let plain = !key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
    match form.focus {
        1 => {
            if let Some(d) = cycle_delta(form.type_labels().len(), key.code) {
                form.cycle_type(d);
            }
        }
        3 if form.level_labels().is_some() => {
            if let Some(labels) = form.level_labels()
                && let Some(d) = cycle_delta(labels.len(), key.code)
            {
                form.cycle_level(d);
            }
        }
        4 if plain => {
            if matches!(
                key.code,
                KeyCode::Char(' ') | KeyCode::Left | KeyCode::Right
            ) {
                form.set_password(!form.password);
            }
        }
        6 if plain => {
            if matches!(
                key.code,
                KeyCode::Char(' ') | KeyCode::Left | KeyCode::Right
            ) {
                form.set_age(!form.age);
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

fn pack_fs_check(dest_dir: &Path, dest: &Path, pub_path: Option<&Path>) -> Result<(), String> {
    if !dest_dir.is_dir() {
        return Err(format!(
            "Folder is not an existing local directory: {}",
            dest_dir.display()
        ));
    }
    if std::fs::symlink_metadata(dest).is_ok() {
        return Err(format!("{} exists", dest.display()));
    }
    if let Some(p) = pub_path {
        archive::validate_pub_file(p).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(in crate::app) struct PackCheckOut {
    form: Box<PackForm>,
    check: Result<(), String>,
    srcs: Vec<PathBuf>,
    dest: PathBuf,
    opts: PackOptions,
    suffix: &'static str,
    pub_path: Option<PathBuf>,
}

impl App {
    /// Directory the prompts start in: the other panel's, unless that one is no local directory.
    pub(super) fn pack_dir(&self) -> PathBuf {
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
        // in-memory Entry data from the last listing: no stat on a stalled mount on the UI thread
        let entries = panel.target_entries();
        let Some(first_e) = entries.first() else {
            return;
        };
        let first = &panel.path().join(&first_e.name);
        let is_file = !first_e.is_dir && !first_e.is_symlink;
        let is_dir = first_e.is_dir && !first_e.is_symlink;
        let single_file = entries.len() == 1 && is_file;
        let targets: Vec<PathBuf> = entries.iter().map(|e| panel.path().join(&e.name)).collect();
        let auto_stem = if targets.len() == 1 {
            target_stem(first, is_dir)
        } else {
            panel
                .path()
                .file_name()
                .map_or_else(|| "archive".into(), OsStr::to_string_lossy)
                .into_owned()
        };
        let full_name = if targets.len() == 1 {
            first
                .file_name()
                .map_or_else(|| auto_stem.clone(), |s| s.to_string_lossy().into_owned())
        } else {
            auto_stem.clone()
        };
        let type_idx = initial_type_idx(single_file, &self.pack_format);
        let format = ALL_TYPES[type_indices(single_file, false, false)[type_idx]].format;
        let level_idx = default_level_idx_for(format);
        let folder = LineEdit::from(self.pack_dir().to_string_lossy().into_owned());
        let pub_key_path = self.age_pub_hist.last().cloned().unwrap_or_default();
        let pub_key_display = self
            .age_pub_hist
            .last()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let pub_key = LineEdit::from(pub_key_display.clone());
        let pub_hist = self.age_pub_hist.iter().rev().cloned().collect();
        self.mode = Mode::Pack(Box::new(PackForm {
            name: LineEdit::from(auto_stem.clone()),
            folder,
            type_idx,
            level_idx,
            focus: 0,
            password: false,
            password_text: LineEdit::default(),
            age: false,
            pub_key,
            pub_hist,
            error: None,
            pub_key_path,
            pub_key_display,
            targets,
            single_file,
            auto_stem,
            full_name,
        }));
    }

    pub(super) fn pack_key(&mut self, key: KeyEvent, mut form: Box<PackForm>) {
        match key.code {
            KeyCode::Esc | KeyCode::F(10) => return,
            KeyCode::Enter | KeyCode::F(4) => {
                if let Err(msg) = self.pack_confirm(&form) {
                    form.error = Some(msg);
                    self.mode = Mode::Pack(form);
                }
                return;
            }
            KeyCode::F(2) if form.focus == 7 && form.age => self.browse_pack_key(&mut form),
            KeyCode::Up | KeyCode::Down
                if form.focus == 7 && form.age && key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                form.step_pub_history(key.code == KeyCode::Down);
            }
            KeyCode::Tab | KeyCode::Down => {
                // step_focus always returns endpoints: end on Age (6) or Public key (7), never hidden
                let end = if form.age { 8 } else { 7 };
                let focus = form.focus;
                form.focus = step_focus(0..end, focus, 1, |i| form.row_hidden(i));
                form.error = None;
            }
            KeyCode::BackTab | KeyCode::Up => {
                let end = if form.age { 8 } else { 7 };
                let focus = form.focus;
                form.focus = step_focus(0..end, focus, -1, |i| form.row_hidden(i));
                form.error = None;
            }
            _ => pack_field_key(&mut form, key),
        }
        self.mode = Mode::Pack(form);
    }

    /// Mouse action in the pack dialog.
    pub fn pack_click(&mut self, click: PackClick) {
        let mut mode = std::mem::replace(&mut self.mode, Mode::Normal);
        if let Mode::Pack(form) = &mut mode {
            self.pack_click_in(click, form);
        }
        if matches!(self.mode, Mode::Normal) {
            self.mode = mode;
        }
    }

    fn pack_click_in(&mut self, click: PackClick, form: &mut PackForm) {
        match click {
            PackClick::Focus(r) => {
                if r < 8 && !form.row_hidden(r) {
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
                    form.focus = 3;
                    form.cycle_level(1);
                    form.error = None;
                }
            }
            PackClick::Type(k) => {
                if k < form.type_labels().len() {
                    form.focus = 1;
                    if k != form.type_idx {
                        form.set_type(k);
                    }
                    form.error = None;
                }
            }
            PackClick::Level(k) => {
                if let Some(labels) = form.level_labels()
                    && k < labels.len()
                {
                    form.focus = 3;
                    form.level_idx = k;
                    form.error = None;
                }
            }
            PackClick::Password(on) => {
                form.focus = 4;
                form.set_password(on);
            }
            PackClick::TogglePassword => {
                form.focus = 4;
                let on = !form.password;
                form.set_password(on);
            }
            PackClick::Age(on) => {
                form.focus = 6;
                form.set_age(on);
            }
            PackClick::ToggleAge => {
                form.focus = 6;
                let on = !form.age;
                form.set_age(on);
            }
            PackClick::BrowseKey => {
                self.browse_pack_key(form);
            }
            PackClick::PickPubHistory(i) => {
                if let Some(p) = form.pub_hist.get(i).cloned() {
                    form.set_pub_key_path(p);
                    form.focus = 7;
                }
            }
        }
    }

    fn pack_confirm(&mut self, form: &PackForm) -> Result<(), String> {
        let base = pack_base(&form.name.text, form.is_none_age())?;
        let ft = form.folder.text.as_str();
        if ft.is_empty() {
            return Err("Folder is empty".into());
        }
        if form.password && form.password_text.text.is_empty() {
            return Err("Password is empty".into());
        }
        let pub_path = if form.age {
            let p = form.pub_key_source();
            if p.as_os_str().is_empty() {
                return Err("Public key file is required".into());
            }
            Some(p)
        } else {
            None
        };
        let mut fname = OsString::from(base);
        fname.push(form.suffix());
        let opts = form.pack_options();
        if opts.format != Format::Single(Codec::None)
            && Format::detect(Path::new(&fname)) != Some(opts.format)
        {
            return Err(format!(
                "File name '{}': ending reopens as a different archive type; change File name",
                fname.to_string_lossy()
            ));
        }
        let dest_dir = self.panels[self.active].path().join(ft);
        let dest = dest_dir.join(fname);
        let srcs = form.targets.clone();
        let suffix = form.remembered_suffix();
        // stat and key-file reads on a stalled mount must not freeze the UI: preflight in worker
        let check_dest = dest.clone();
        let check_pub = pub_path.clone();
        let mut form_box = Box::new(form.clone());
        form_box.error = None;
        // password already lives in `opts` for the pack worker; drop the form's copy
        form_box.password_text = LineEdit::default();
        self.spawn("Checking", dest, u64::MAX, false, move |_p, _c| {
            let check = pack_fs_check(&dest_dir, &check_dest, check_pub.as_deref());
            Done::PackChecked(PackCheckOut {
                form: form_box,
                check,
                srcs,
                dest: check_dest,
                opts,
                suffix,
                pub_path,
            })
        });
        Ok(())
    }

    pub(super) fn pack_checked(&mut self, out: PackCheckOut, cancelled: bool) {
        let PackCheckOut {
            mut form,
            check,
            srcs,
            dest,
            opts,
            suffix,
            pub_path,
        } = out;
        if cancelled {
            self.mode = Mode::Pack(form);
            return;
        }
        if let Err(msg) = check {
            form.error = Some(msg);
            self.mode = Mode::Pack(form);
            return;
        }
        self.remember_pack_settings(suffix, pub_path.as_deref());
        self.spawn(
            "Packing",
            dest.clone(),
            u64::MAX,
            false,
            move |progress, cancel| {
                Done::Packed(
                    archive::pack(&srcs, &dest, opts, progress, cancel)
                        .map_err(tc_core::Error::from),
                )
            },
        );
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
                "No archive marked (.zip, .tar*, .gz, .bz2, .xz, .zst, .lz4, .br, .rar, .7z, .cab, .deb, .rpm, .jar, .apk, .age)."
                    .into(),
            );
        }
        archives
    }

    /// Alt+F6: asks the directory the marked archives (else the cursor one) are unpacked into;
    /// with any `.age` archive marked, one identity key dialog comes first; encrypted `.zip` /
    /// `.rar` / `.7z` also bring up the password prompt (both prompts when both are marked).
    pub(super) fn unpack_open(&mut self) {
        let archives = self.marked_archives();
        if archives.is_empty() {
            return;
        }
        if archives.iter().any(|f| is_age_path(f)) {
            return self.age_prompt_open(AgeKeyPurpose::UnpackTo, archives);
        }
        if archives.iter().any(|f| is_pw_path(f)) {
            return self.probe_passwords(PasswordPurpose::UnpackTo, archives, None, None);
        }
        let text = self.pack_dir().to_string_lossy().into_owned();
        self.mode = Mode::Transfer(Op::Unpack, archives, LineEdit::from(text));
    }

    /// Alt+Shift+F6: each marked archive into a new directory next to it, named after the
    /// archive without its ending (`logs.tar.gz` into `logs/`), without asking (except age
    /// identity key or `.zip` / `.rar` / `.7z` password).
    pub(super) fn unpack_here(&mut self) {
        let archives = self.marked_archives();
        if archives.is_empty() {
            return;
        }
        if archives.iter().any(|f| is_age_path(f)) {
            return self.age_prompt_open(AgeKeyPurpose::UnpackHere, archives);
        }
        if archives.iter().any(|f| is_pw_path(f)) {
            return self.probe_passwords(PasswordPurpose::UnpackHere, archives, None, None);
        }
        self.spawn_unpack_to(archives, None, None, None, Vec::new());
    }

    /// Enter in the unpack prompt: unpack in a worker; a relative `text` is in this panel.
    pub(super) fn unpack_run(&mut self, srcs: Vec<PathBuf>, text: &str) {
        let dest = self.panels[self.active].path().join(text);
        self.spawn_unpack_to(srcs, Some(dest), None, None, Vec::new());
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ALL_TYPES, MULTI_TYPE_LABELS, PackClick, PackForm, TYPE_LABELS, is_known_pack_suffix,
        pack_base,
    };
    use crate::app::tests::{key, settle, two_panels, wait, with};
    use crate::app::{App, Mode, Op};
    use crate::{KeyCode, KeyModifiers};
    use std::path::Path;
    use tc_core::archive::{AgeIdentities, Archive, Codec, Format, PackOptions};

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

    fn extract_age_one(file: &Path, key_file: &Path) -> Vec<u8> {
        let (p, c) = Default::default();
        let ids = std::sync::Arc::new(AgeIdentities::from_file(key_file).unwrap());
        let a = Archive::open_with_age(file, Some(ids), &p, &c).unwrap();
        assert_eq!(Format::detect(file), Some(Format::SingleAge));
        assert_eq!(a.items.len(), 1);
        let inner = a.items[0].path.clone();
        let (_t, f) = a.extract_temp(&inner, u64::MAX, &p, &c).unwrap();
        std::fs::read(f).unwrap()
    }

    fn extract_one(file: &Path) -> Vec<u8> {
        let (p, c) = Default::default();
        let a = Archive::open(file, &p, &c).unwrap();
        assert_eq!(a.items.len(), 1, "single-file archive reopens as one item");
        let inner = a.items[0].path.clone();
        let (_t, f) = a.extract_temp(&inner, u64::MAX, &p, &c).unwrap();
        std::fs::read(f).unwrap()
    }

    #[test]
    fn type_tables_labels_and_defaults_are_consistent() {
        assert_eq!(
            TYPE_LABELS,
            [
                "zip", "xz", "tar.xz", "tar", "tar.gz", "tar.bz2", "gz", "bz2", "7z"
            ]
        );
        assert_eq!(
            MULTI_TYPE_LABELS,
            ["zip", "tar.xz", "tar", "tar.gz", "tar.bz2", "7z"]
        );
        for (i, t) in ALL_TYPES.iter().take(8).enumerate() {
            assert_eq!(TYPE_LABELS[i], t.label);
            assert_eq!(t.single_file, matches!(t.format, Format::Single(_)));
        }
        assert_eq!(ALL_TYPES[8].label, "none");
        assert_eq!(ALL_TYPES[8].suffix, "");
        assert!(is_known_pack_suffix(".tar.gz"));
        for s in ["", ".age", ".tar.gz.age", ".rar"] {
            assert!(
                !is_known_pack_suffix(s),
                "{s} must not be a plain pack_format"
            );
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

        let multi_cases: [(usize, &str, Option<usize>, &[&str]); 6] = [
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
            (
                5,
                ".7z",
                Some(2),
                &["-1 (fast)", "-5", "-6 (default)", "-9 (max)"],
            ),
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
        wait(&mut app);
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
        wait(&mut app);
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
    fn pack_trims_file_name_whitespace() {
        assert_eq!(pack_base("  report.zip \t", false).unwrap(), "report");
        assert_eq!(
            pack_base(" \u{2003}my file .zip  ", false).unwrap(),
            "my file"
        );
        assert_eq!(
            pack_base("  backup.zip \u{2003}", true).unwrap(),
            "backup.zip"
        );
        assert_eq!(pack_base("  note .age ", true).unwrap(), "note");
        assert!(pack_base(" \t\u{2003} ", false).is_err());

        let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(src.path().join("report.txt"), "x").unwrap();
        let mut app = two_panels(src.path(), dst.path());
        settle(&mut app);
        cursor_on(&mut app, "report.txt");
        alt_f5(&mut app);
        app.set_line(" \t  my arc.zip \u{2003} ".into(), 0);
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(matches!(app.mode, Mode::Normal));
        assert!(dst.path().join("my arc.zip").is_file());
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
        for bad in [
            "",
            " \t\u{2003} ",
            ".",
            "..",
            "../evil.zip",
            "a\\b",
            ".zip",
            "sub/name.tar",
        ] {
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
            app.pack_click(PackClick::Focus(2));
            app.set_line(bad_dir.into(), 0);
            key(&mut app, KeyCode::Enter);
            wait(&mut app);
            assert!(matches!(&app.mode, Mode::Pack(f) if f.error.is_some()));
        }
        assert_eq!(std::fs::read_dir(dst.path()).unwrap().count(), 1);
        assert_eq!(app.pack_format, ".zip");

        // existing target: error mentions exists, file untouched, remembered format untouched
        std::fs::write(dst.path().join("d.tar.xz"), "old").unwrap();
        app.pack_click(PackClick::Focus(0));
        app.set_line("d".into(), 1);
        app.pack_click(PackClick::Focus(2));
        app.set_line(dst.path().to_string_lossy().into_owned(), 0);
        app.pack_click(PackClick::Type(type_index(&app, ".tar.xz")));
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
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

        // pick tar: Level row (3) hidden, Tab skips it; rows: 0 Name, 1 Type, 2 Folder, 4 Password chk
        app.pack_click(PackClick::Type(2));
        assert_eq!(form(&app).suffix(), ".tar");
        app.pack_click(PackClick::Focus(3)); // hidden row cannot be focused
        assert_eq!(form(&app).focus, 1);
        key(&mut app, KeyCode::Tab);
        assert_eq!(form(&app).focus, 2); // Folder
        key(&mut app, KeyCode::Tab);
        assert_eq!(form(&app).focus, 4); // Encrypt with password checkbox (Level skipped)
        key(&mut app, KeyCode::Up);
        assert_eq!(form(&app).focus, 2);
        key(&mut app, KeyCode::Up);
        assert_eq!(form(&app).focus, 1);
        key(&mut app, KeyCode::Tab);
        assert_eq!(form(&app).focus, 2);
        key(&mut app, KeyCode::BackTab);
        assert_eq!(form(&app).focus, 1);

        // Left on Type wraps to last type (7z, 6 multi items: index 5)
        app.pack_click(PackClick::Type(0));
        assert_eq!(form(&app).suffix(), ".zip");
        key(&mut app, KeyCode::Left);
        assert_eq!(form(&app).suffix(), ".7z");
        assert_eq!(form(&app).level_idx, 2);
        key(&mut app, KeyCode::Right);
        assert_eq!(form(&app).suffix(), ".zip");
        key(&mut app, KeyCode::Char(' '));
        assert_eq!(form(&app).suffix(), ".tar.xz");

        // Tab to Folder then Level: Right and Space advance, Left goes back (wraps)
        key(&mut app, KeyCode::Tab);
        assert_eq!(form(&app).focus, 2);
        key(&mut app, KeyCode::Tab);
        assert_eq!(form(&app).focus, 3);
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
        assert_eq!(form(&app).focus, 3);
        assert_eq!(form(&app).level_idx, 3);
        app.pack_click(PackClick::CycleType); // .tar.xz -> .tar (no Level row)
        assert_eq!(form(&app).suffix(), ".tar");
        assert_eq!(form(&app).focus, 1);
        assert_eq!(form(&app).level_idx, form(&app).default_level_idx());
        app.pack_click(PackClick::CycleLevel); // ignored on .tar
        assert_eq!(form(&app).focus, 1);
        app.pack_click(PackClick::CycleType); // .tar -> .tar.gz
        app.pack_click(PackClick::CycleLevel);
        assert_eq!(form(&app).focus, 3);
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

        app.pack_click(PackClick::Focus(2));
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
        app.pack_click(PackClick::Focus(2));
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

    #[test]
    fn single_file_names_roundtrip_and_ambiguous_names_refused() {
        let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(
            src.path().join("a.tar"),
            b"raw bytes in a file called a.tar",
        )
        .unwrap();
        std::fs::write(src.path().join("a.tar.gz"), b"raw gz-suffixed payload").unwrap();
        std::fs::write(src.path().join("backup.zip"), b"zip-looking raw file").unwrap();
        let key_file = src.path().join("one.key");
        let pub_file = src.path().join("one.pub");
        #[allow(deprecated)]
        {
            let sk = age::x25519::Identity::generate();
            use age::secrecy::ExposeSecret;
            std::fs::write(&key_file, sk.to_string().expose_secret()).unwrap();
            std::fs::write(&pub_file, format!("{}\n", sk.to_public())).unwrap();
        }
        let mut app = two_panels(src.path(), dst.path());
        app.age_pub_hist = vec![pub_file.clone()];
        settle(&mut app);

        // a.tar as single gz auto-names a.gz and reopens as one raw file
        cursor_on(&mut app, "a.tar");
        alt_f5(&mut app);
        app.pack_click(PackClick::Type(type_index(&app, ".gz")));
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(matches!(app.mode, Mode::Normal));
        let gz = dst.path().join("a.gz");
        assert!(gz.is_file());
        assert_eq!(Format::detect(&gz), Some(Format::Single(Codec::Gz)));
        assert_eq!(extract_one(&gz), b"raw bytes in a file called a.tar");

        // double .tar suffix typed for gz (a.tar.tar) would become a.tar.gz -> refused inline
        alt_f5(&mut app);
        app.pack_click(PackClick::Type(type_index(&app, ".gz")));
        app.pack_click(PackClick::Focus(0));
        app.set_line("a.tar.tar".into(), 0);
        key(&mut app, KeyCode::Enter);
        assert!(matches!(&app.mode, Mode::Pack(f) if f.error.is_some()));
        assert!(!dst.path().join("a.tar.gz").exists());

        // backup.zip age none keeps full basename -> backup.zip.age (SingleAge, not zip/tar)
        cursor_on(&mut app, "backup.zip");
        alt_f5(&mut app);
        app.pack_click(PackClick::ToggleAge);
        app.pack_click(PackClick::Type(type_index(&app, "")));
        assert_eq!(form(&app).name.text, "backup.zip");
        // find age type position via label (index 2 in AGE_SINGLE_INDICES is none)
        let none_pos = form(&app)
            .type_labels()
            .iter()
            .position(|l| *l == "none")
            .unwrap();
        app.pack_click(PackClick::Type(none_pos));
        assert_eq!(form(&app).name.text, "backup.zip");
        assert_eq!(form(&app).suffix(), ".age");
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(
            matches!(app.mode, Mode::Normal),
            "backup.zip.age pack failed"
        );
        assert!(dst.path().join("backup.zip.age").is_file());
        assert_eq!(
            Format::detect(&dst.path().join("backup.zip.age")),
            Some(Format::SingleAge)
        );
        assert_eq!(
            extract_age_one(&dst.path().join("backup.zip.age"), &key_file),
            b"zip-looking raw file"
        );

        // a.tar.gz age none auto-name a.tar.gz.age reopens as TarAge(Gz) -> refused inline
        cursor_on(&mut app, "a.tar.gz");
        alt_f5(&mut app);
        app.pack_click(PackClick::ToggleAge);
        let none_pos = form(&app)
            .type_labels()
            .iter()
            .position(|l| *l == "none")
            .unwrap();
        app.pack_click(PackClick::Type(none_pos));
        assert_eq!(form(&app).name.text, "a.tar.gz");
        key(&mut app, KeyCode::Enter);
        assert!(matches!(&app.mode, Mode::Pack(f) if f.error.is_some()));
        assert!(!dst.path().join("a.tar.gz.age").exists());

        // typed name without .tar.gz collision roundtrips as one SingleAge file
        app.pack_click(PackClick::Focus(0));
        app.set_line("rawgz".into(), 0);
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(matches!(app.mode, Mode::Normal), "rawgz.age pack failed");
        let out = dst.path().join("rawgz.age");
        assert_eq!(Format::detect(&out), Some(Format::SingleAge));
        assert_eq!(extract_age_one(&out, &key_file), b"raw gz-suffixed payload");
    }

    #[test]
    fn pack_preflight_esc_cancels_back_to_dialog_without_saving() {
        let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(src.path().join("f.txt"), "body").unwrap();
        let mut app = two_panels(src.path(), dst.path());
        app.config_dir = Some(dst.path().join("cfg"));
        settle(&mut app);
        cursor_on(&mut app, "f.txt");
        alt_f5(&mut app);
        app.pack_click(PackClick::Type(type_index(&app, ".tar.xz")));
        key(&mut app, KeyCode::Enter);
        assert!(matches!(app.mode, Mode::Work(_)), "Checking worker started");
        key(&mut app, KeyCode::Esc);
        wait(&mut app);
        assert!(matches!(&app.mode, Mode::Pack(f) if f.error.is_none()));
        assert!(!dst.path().join("f.txt.tar.xz").exists());
        assert_eq!(
            app.pack_format, ".zip",
            "cancelled preflight saved pack_format"
        );
        assert!(!dst.path().join("cfg/settings").exists());
    }

    #[test]
    fn pack_password_checkbox_narrows_type_focus_and_excludes_age() {
        let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir(src.path().join("d")).unwrap();
        let mut app = two_panels(src.path(), dst.path());
        settle(&mut app);
        cursor_on(&mut app, "d");
        alt_f5(&mut app);
        assert!(!form(&app).password);

        app.pack_click(PackClick::Password(true));
        assert!(form(&app).password && !form(&app).age);
        assert_eq!(form(&app).focus, 4);
        assert_eq!(form(&app).type_labels(), ["zip", "7z"]);
        assert_eq!(form(&app).suffix(), ".zip");

        // Tab order with Level shown and password on (age pub key row 7 hidden): 0,1,2,3,4,5,6
        app.pack_click(PackClick::Focus(0));
        for want in [1, 2, 3, 4, 5, 6, 6] {
            key(&mut app, KeyCode::Tab);
            assert_eq!(form(&app).focus, want);
        }
        for want in [5, 4, 3, 2, 1, 0, 0] {
            key(&mut app, KeyCode::BackTab);
            assert_eq!(form(&app).focus, want);
        }

        // keyboard Space / arrows toggle row 4, Ctrl+Left does not
        app.pack_click(PackClick::Focus(4));
        key(&mut app, KeyCode::Char(' '));
        assert!(!form(&app).password);
        assert_eq!(form(&app).type_labels(), MULTI_TYPE_LABELS);
        key(&mut app, KeyCode::Right);
        assert!(form(&app).password);
        with(&mut app, KeyCode::Left, KeyModifiers::CONTROL);
        assert!(form(&app).password);

        // 7z stays selected when toggling password on and off
        app.pack_click(PackClick::Password(false));
        app.pack_click(PackClick::Type(type_index(&app, ".7z")));
        assert_eq!(form(&app).suffix(), ".7z");
        assert_eq!(
            form(&app).level_labels().unwrap(),
            ["-1 (fast)", "-5", "-6 (default)", "-9 (max)"]
        );
        app.pack_click(PackClick::Password(true));
        assert_eq!(form(&app).suffix(), ".7z");
        assert_eq!(form(&app).pack_options().format, Format::SevenZ);
        app.pack_click(PackClick::Password(false));
        assert_eq!(form(&app).suffix(), ".7z");

        // mutual exclusion: password -> age -> password
        app.pack_click(PackClick::ToggleAge);
        assert!(form(&app).age && !form(&app).password);
        assert_eq!(form(&app).suffix(), ".tar.gz.age");
        app.pack_click(PackClick::Password(true));
        assert!(form(&app).password && !form(&app).age);
        assert_eq!(form(&app).type_labels(), ["zip", "7z"]);
        assert_eq!(form(&app).suffix(), ".zip");
        app.pack_click(PackClick::Focus(7)); // hidden pub key cannot be focused
        assert_ne!(form(&app).focus, 7);
    }

    #[test]
    fn pack_password_masked_row_takes_keys_paste_and_refuses_empty() {
        let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(src.path().join("report.txt"), "x").unwrap();
        let mut app = two_panels(src.path(), dst.path());
        settle(&mut app);
        cursor_on(&mut app, "report.txt");
        alt_f5(&mut app);

        app.pack_click(PackClick::Focus(5)); // hidden while password off
        assert_eq!(form(&app).focus, 0);
        app.pack_click(PackClick::TogglePassword);
        app.pack_click(PackClick::Focus(5));
        assert_eq!(form(&app).focus, 5);
        assert!(form_mut(&mut app).line_mut().is_some_and(|l| l.secret));

        app.on_paste("Sec".into());
        crate::app::tests::type_keys(&mut app, "ret-1");
        assert_eq!(form(&app).password_text.text, "Secret-1");
        assert_eq!(form(&app).password_view().text, "********");
        assert!(form(&app).password_view().secret);

        // widget set_line on secret row moves caret only, never replaces secret with stars
        app.set_line("********".into(), 2);
        assert_eq!(form(&app).password_text.text, "Secret-1");
        assert_eq!(form(&app).password_text.cur, 2);

        // clear with Ctrl+U then Pack: empty password refused inline, nothing written
        with(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL);
        assert!(form(&app).password_text.text.is_empty());
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(
            matches!(&app.mode, Mode::Pack(f) if f.error.as_deref() == Some("Password is empty")),
            "expected inline empty password error"
        );
        assert_eq!(std::fs::read_dir(dst.path()).unwrap().count(), 0);
        assert_eq!(app.pack_format, ".zip");
    }

    #[test]
    fn pack_password_zip_and_7z_roundtrip_and_plain_7z() {
        let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir(src.path().join("d")).unwrap();
        std::fs::write(src.path().join("d/f.txt"), "packed secret body").unwrap();
        let mut app = two_panels(src.path(), dst.path());
        app.config_dir = Some(src.path().join("cfg"));
        settle(&mut app);

        for (suffix, name, pw) in [
            (".zip", "d.zip", "ZipPw-123-Secret"),
            (".7z", "d.7z", "SevenPw-456-Secret"),
        ] {
            cursor_on(&mut app, "d");
            alt_f5(&mut app);
            app.pack_click(PackClick::Type(type_index(&app, suffix)));
            app.pack_click(PackClick::Password(true));
            app.pack_click(PackClick::Focus(5));
            crate::app::tests::type_keys(&mut app, pw);
            key(&mut app, KeyCode::Enter);
            wait(&mut app);
            assert!(matches!(app.mode, Mode::Normal), "{name} pack failed");
            assert!(dst.path().join(name).is_file());
            assert_eq!(app.pack_format, suffix);

            // next Alt+F5 starts with password unchecked and clean field
            key(&mut app, KeyCode::Esc);
            alt_f5(&mut app);
            assert_eq!(form(&app).suffix(), suffix);
            assert!(!form(&app).password && form(&app).password_text.text.is_empty());
            key(&mut app, KeyCode::Esc);

            // unpack in dst panel: encrypted archive asks password, wrong rejected inline
            app.active = 1;
            cursor_on(&mut app, name);
            with(&mut app, KeyCode::F(6), KeyModifiers::ALT);
            wait(&mut app);
            assert!(matches!(&app.mode, Mode::Password(f) if f.has_folder()));
            crate::app::tests::type_keys(&mut app, "definitely-wrong");
            key(&mut app, KeyCode::Enter);
            wait(&mut app);
            assert!(
                matches!(&app.mode, Mode::Password(f) if f.error.as_deref() == Some("Wrong password"))
            );
            with(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL);
            crate::app::tests::type_keys(&mut app, pw);
            let out_dir = src.path().join(format!("unpacked{suffix}"));
            key(&mut app, KeyCode::Tab); // Folder row
            app.set_line(out_dir.to_string_lossy().into_owned(), 0);
            key(&mut app, KeyCode::Enter);
            wait(&mut app);
            assert!(matches!(app.mode, Mode::Normal), "{name} unpack failed");
            assert_eq!(
                std::fs::read(out_dir.join("d/f.txt")).unwrap(),
                b"packed secret body"
            );
            app.active = 0;
        }

        // plain 7z pack without password, then Alt+Shift+F6 unpacks without password prompt
        cursor_on(&mut app, "d");
        alt_f5(&mut app);
        app.pack_click(PackClick::Type(type_index(&app, ".7z")));
        app.pack_click(PackClick::Focus(0));
        app.set_line("plain7".into(), 0);
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(dst.path().join("plain7.7z").is_file());

        app.active = 1;
        cursor_on(&mut app, "plain7.7z");
        with(
            &mut app,
            KeyCode::F(6),
            KeyModifiers::ALT | KeyModifiers::SHIFT,
        );
        wait(&mut app);
        assert!(matches!(app.mode, Mode::Normal), "plain 7z asked password");
        assert_eq!(
            std::fs::read(dst.path().join("plain7/d/f.txt")).unwrap(),
            b"packed secret body"
        );

        // settings / session files never contain either password
        app.save_session().unwrap();
        let cfg = src.path().join("cfg");
        for e in std::fs::read_dir(&cfg).into_iter().flatten().flatten() {
            if e.path().is_file() {
                let b = std::fs::read(e.path()).unwrap();
                for pw in ["ZipPw-123-Secret", "SevenPw-456-Secret"] {
                    assert!(
                        !String::from_utf8_lossy(&b).contains(pw),
                        "password in {e:?}"
                    );
                }
            }
        }
    }
}
