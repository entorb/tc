//! age key prompts (open / unpack `.age`), native key file pickers, key history stepping.

use super::widgets::{edit_key, step_focus};
use super::{App, Done, Mode, PackForm, PasswordPurpose, is_pw_path};
use crate::{KeyCode, KeyEvent, KeyModifiers};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tc_core::archive::{AgeIdentities, Format};
use tc_core::cmdline::LineEdit;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AgeKeyPurpose {
    Open { side: usize },
    UnpackHere,
    UnpackTo,
}

pub struct AgeKeyForm {
    pub key: LineEdit,
    pub folder: LineEdit,
    /// Recent identity key paths, newest first (for Ctrl+Up/Down and the dropdown).
    pub key_hist: Vec<PathBuf>,
    pub focus: usize,
    pub error: Option<String>,
    /// Exact path from picker / history / prefill (`key` shows its lossy text). Used while
    /// `key.text == key_display`; once the user edits the text, the text is the path.
    key_path: PathBuf,
    key_display: String,
    /// Exact destination folder from prefill (`folder` shows its lossy text); used while
    /// `folder.text == folder_display`, once edited the typed text is the path.
    folder_path: PathBuf,
    folder_display: String,
    pub(super) purpose: AgeKeyPurpose,
    pub(super) targets: Vec<PathBuf>,
}

impl AgeKeyForm {
    pub fn has_folder(&self) -> bool {
        self.purpose == AgeKeyPurpose::UnpackTo
    }

    pub fn is_open(&self) -> bool {
        matches!(self.purpose, AgeKeyPurpose::Open { .. })
    }

    pub fn subtitle(&self) -> String {
        let n = self.targets.len();
        match self.purpose {
            AgeKeyPurpose::Open { .. } => "Opens a read-only archive panel".into(),
            AgeKeyPurpose::UnpackTo => format!("Unpack {n} archive(s) into Folder"),
            AgeKeyPurpose::UnpackHere => {
                format!("Unpack {n} archive(s) into a new folder beside each one")
            }
        }
    }

    pub fn ok_label(&self) -> &'static str {
        if self.is_open() { "Open" } else { "Unpack" }
    }

    pub fn line_mut(&mut self) -> Option<&mut LineEdit> {
        match self.focus {
            0 => Some(&mut self.key),
            1 if self.has_folder() => Some(&mut self.folder),
            _ => None,
        }
    }

    pub(super) fn key_source(&self) -> PathBuf {
        if self.key.text == self.key_display {
            self.key_path.clone()
        } else {
            PathBuf::from(&self.key.text)
        }
    }

    pub(super) fn set_key_path(&mut self, path: PathBuf) {
        let display = path.to_string_lossy().into_owned();
        self.key = LineEdit::from(display.clone());
        self.key_display = display;
        self.key_path = path;
        self.error = None;
    }

    pub(super) fn folder_source(&self) -> PathBuf {
        if self.folder.text == self.folder_display {
            self.folder_path.clone()
        } else {
            PathBuf::from(&self.folder.text)
        }
    }

    fn row_count(&self) -> usize {
        if self.has_folder() { 2 } else { 1 }
    }
}

/// What a mouse did in the age identity prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgeKeyClick {
    Focus(usize),
    Browse,
    PickKeyHistory(usize),
}

pub(super) fn is_age_path(p: &Path) -> bool {
    Format::detect(p).is_some_and(Format::is_age)
}

/// Next older (`older`) or newer path in `hist` (newest first) relative to `current`.
/// From an unlisted draft, Ctrl+Down picks the newest entry; endpoints stop.
pub(super) fn history_step(hist: &[PathBuf], current: &Path, older: bool) -> Option<PathBuf> {
    let at = hist.iter().position(|v| v.as_path() == current);
    let next = match (at, older) {
        (None, true) => Some(0),
        (Some(i), true) => i.checked_add(1),
        (Some(i), false) => i.checked_sub(1),
        (None, false) => None,
    };
    next.and_then(|i| hist.get(i)).cloned()
}

/// Start directory of the key file picker: the current path if a dir, else its parent when
/// that exists, else `fallback`.
fn start_dir(current: &str, fallback: &Path) -> PathBuf {
    let p = Path::new(current);
    if p.is_dir() {
        return p.to_owned();
    }
    if let Some(parent) = p.parent()
        && !parent.as_os_str().is_empty()
        && parent.is_dir()
    {
        return parent.to_owned();
    }
    fallback.to_owned()
}

#[cfg(test)]
fn pick_native(_app: &App, _title: &str, _current: &str) -> Option<PathBuf> {
    None
}

#[cfg(not(test))]
// shortcut: native modal blocks UI while open, like Settings editor picker
fn pick_native(app: &App, title: &str, current: &str) -> Option<PathBuf> {
    let start = start_dir(current, app.panels[app.active].path());
    rfd::FileDialog::new()
        .set_title(title)
        .set_directory(start)
        .pick_file()
}

pub(in crate::app) struct AgeKeyCheckOut {
    pub form: Box<AgeKeyForm>,
    pub key_path: PathBuf,
    /// `Ok(Some(ids))`: all prechecks passed; `Ok(None)`: cancelled; `Err(msg)`: validation error.
    pub result: Result<Option<Arc<AgeIdentities>>, String>,
}

fn age_precheck(
    key_path: &Path,
    targets: &[PathBuf],
    cancel: &AtomicBool,
) -> Result<Option<Arc<AgeIdentities>>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let ids = Arc::new(AgeIdentities::from_file(key_path).map_err(|e| e.to_string())?);
    for f in targets.iter().filter(|f| is_age_path(f)) {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        ids.check_archive(f)
            .map_err(|e| format!("{}: {e}", f.display()))?;
    }
    Ok(Some(ids))
}

impl App {
    pub(super) fn open_archive_path(&mut self, side: usize, file: PathBuf) {
        if is_age_path(&file) {
            return self.age_prompt_open(AgeKeyPurpose::Open { side }, vec![file]);
        }
        if is_pw_path(&file) {
            return self.probe_passwords(PasswordPurpose::Open { side }, vec![file], None, None);
        }
        self.spawn_archive(side, file);
    }

    pub(super) fn age_prompt_open(&mut self, purpose: AgeKeyPurpose, targets: Vec<PathBuf>) {
        let key_path = self.age_key_hist.last().cloned().unwrap_or_default();
        let key_display = self
            .age_key_hist
            .last()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let key = LineEdit::from(key_display.clone());
        let folder_path = self.pack_dir();
        let folder_display = folder_path.to_string_lossy().into_owned();
        let folder = LineEdit::from(folder_display.clone());
        let key_hist = self.age_key_hist.iter().rev().cloned().collect();
        self.mode = Mode::AgeKey(Box::new(AgeKeyForm {
            key,
            folder,
            key_hist,
            focus: 0,
            error: None,
            key_path,
            key_display,
            folder_path,
            folder_display,
            purpose,
            targets,
        }));
    }

    fn pick_age_key_file(&mut self, title: &str, current: &str) -> Option<PathBuf> {
        if let Some(scripted) = self.age_file_picks.pop_front() {
            return scripted;
        }
        pick_native(self, title, current)
    }

    pub(super) fn browse_pack_key(&mut self, form: &mut PackForm) {
        if !form.age {
            return;
        }
        if let Some(path) = self.pick_age_key_file("Public key file", &form.pub_key.text) {
            form.set_pub_key_path(path);
            form.focus = 7;
        }
    }

    pub(super) fn browse_age_key(&mut self, form: &mut AgeKeyForm) {
        if let Some(path) = self.pick_age_key_file("Identity key file", &form.key.text) {
            form.set_key_path(path);
            form.focus = 0;
        }
    }

    pub(super) fn age_key_key(&mut self, key: KeyEvent, mut form: Box<AgeKeyForm>) {
        match key.code {
            KeyCode::Esc | KeyCode::F(10) => return,
            KeyCode::Enter | KeyCode::F(4) => return self.age_key_confirm(form),
            KeyCode::F(2) if form.focus == 0 => self.browse_age_key(&mut form),
            KeyCode::Up | KeyCode::Down
                if form.focus == 0 && key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                if let Some(p) = history_step(
                    &form.key_hist,
                    &form.key_source(),
                    key.code == KeyCode::Down,
                ) {
                    form.set_key_path(p);
                }
                form.error = None;
            }
            KeyCode::Tab | KeyCode::Down => {
                let n = form.row_count();
                let focus = form.focus;
                form.focus = step_focus(0..n, focus, 1, |_| false);
                form.error = None;
            }
            KeyCode::BackTab | KeyCode::Up => {
                let n = form.row_count();
                let focus = form.focus;
                form.focus = step_focus(0..n, focus, -1, |_| false);
                form.error = None;
            }
            _ => {
                if let Some(l) = form.line_mut() {
                    edit_key(l, key);
                }
                form.error = None;
            }
        }
        self.mode = Mode::AgeKey(form);
    }

    pub fn age_key_click(&mut self, click: AgeKeyClick) {
        let mut mode = std::mem::replace(&mut self.mode, Mode::Normal);
        if let Mode::AgeKey(form) = &mut mode {
            self.age_key_click_in(click, form);
        }
        if matches!(self.mode, Mode::Normal) {
            self.mode = mode;
        }
    }

    fn age_key_click_in(&mut self, click: AgeKeyClick, form: &mut AgeKeyForm) {
        match click {
            AgeKeyClick::Focus(r) => {
                if r < form.row_count() {
                    form.focus = r;
                }
            }
            AgeKeyClick::Browse => {
                form.focus = 0;
                self.browse_age_key(form);
            }
            AgeKeyClick::PickKeyHistory(i) => {
                if let Some(p) = form.key_hist.get(i).cloned() {
                    form.set_key_path(p);
                    form.focus = 0;
                }
            }
        }
    }

    fn age_key_confirm(&mut self, mut form: Box<AgeKeyForm>) {
        let key_path = form.key_source();
        if key_path.as_os_str().is_empty() {
            form.error = Some("Identity key file is required".into());
            self.mode = Mode::AgeKey(form);
            return;
        }
        if form.has_folder() && form.folder.text.is_empty() {
            form.error = Some("Folder is empty".into());
            self.mode = Mode::AgeKey(form);
            return;
        }
        form.error = None;
        let targets = form.targets.clone();
        // Identity file and every .age header may sit on a slow mount: read them in a worker
        // so input handling, repaint and Esc stay responsive. Extraction starts only on OK
        // once every precheck has succeeded in `age_key_checked`.
        self.spawn(
            "Checking",
            key_path.clone(),
            u64::MAX,
            false,
            move |_, cancel| {
                Done::AgeKeyChecked(AgeKeyCheckOut {
                    form,
                    key_path: key_path.clone(),
                    result: age_precheck(&key_path, &targets, cancel),
                })
            },
        );
    }

    pub(super) fn age_key_checked(&mut self, out: AgeKeyCheckOut, cancelled: bool) {
        let AgeKeyCheckOut {
            mut form,
            key_path,
            result,
        } = out;
        if cancelled {
            self.mode = Mode::AgeKey(form);
            return;
        }
        let ids = match result {
            Ok(Some(ids)) => ids,
            Ok(None) => {
                self.mode = Mode::AgeKey(form);
                return;
            }
            Err(msg) => {
                form.error = Some(msg);
                self.mode = Mode::AgeKey(form);
                return;
            }
        };
        self.remember_age_keys(Some(&key_path));
        self.age_key_start(form, ids);
    }

    fn age_key_start(&mut self, form: Box<AgeKeyForm>, ids: Arc<AgeIdentities>) {
        match form.purpose {
            AgeKeyPurpose::Open { side } => {
                if let Some(file) = form.targets.first().cloned() {
                    self.spawn_archive_with(side, file, Some(ids));
                } else {
                    self.mode = Mode::error("No archive to open".into());
                }
            }
            AgeKeyPurpose::UnpackHere | AgeKeyPurpose::UnpackTo => {
                if form.targets.iter().any(|f| is_pw_path(f))
                    && let Some(pw_purpose) = Self::unpack_purpose(form.purpose)
                {
                    // Resolve against active panel now (not process CWD or a later active panel).
                    let folder = form
                        .has_folder()
                        .then(|| self.panels[self.active].path().join(form.folder_source()));
                    self.probe_passwords(pw_purpose, form.targets.clone(), Some(ids), folder);
                } else {
                    self.age_spawn_unpack(&form, ids);
                }
            }
        }
    }

    fn age_spawn_unpack(&mut self, form: &AgeKeyForm, ids: Arc<AgeIdentities>) {
        let dest = if form.has_folder() {
            Some(self.panels[self.active].path().join(form.folder_source()))
        } else {
            None
        };
        self.spawn_unpack_to(form.targets.clone(), dest, Some(ids), None, Vec::new());
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use age::secrecy::ExposeSecret;
    use tc_core::archive::{self, AgeIdentities, Archive, Codec, Format, PackOptions};
    use tc_core::settings;

    use super::super::PackClick;
    use super::super::menu::{AGE_OPEN_FOOTER, AGE_UNPACK_FOOTER, ModBar};
    use super::super::tests::{key, settle, two_panels, wait, with};
    use super::{AgeKeyClick, AgeKeyForm, AgeKeyPurpose, history_step, start_dir};
    use crate::app::{App, Mode, PackForm};
    use crate::{KeyCode, KeyEvent, KeyModifiers};

    fn age_form(app: &App) -> &AgeKeyForm {
        match &app.mode {
            Mode::AgeKey(f) => f,
            _ => panic!("expected Mode::AgeKey"),
        }
    }

    fn pack_form(app: &App) -> &PackForm {
        match &app.mode {
            Mode::Pack(f) => f,
            _ => panic!("expected Mode::Pack"),
        }
    }

    fn pack_form_mut(app: &mut App) -> &mut PackForm {
        match &mut app.mode {
            Mode::Pack(f) => f,
            _ => panic!("expected Mode::Pack"),
        }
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

    fn cursor_row(app: &App, name: &str) -> usize {
        app.panels[app.active]
            .entries()
            .iter()
            .position(|e| e.name == name)
            .unwrap_or_else(|| panic!("{name} not in panel entries"))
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

    fn age_type_pos(app: &App, label: &str) -> usize {
        pack_form(app)
            .type_labels()
            .iter()
            .position(|l| *l == label)
            .unwrap()
    }

    fn pack_line_mut_is_some(app: &mut App, row: usize) -> bool {
        let f = pack_form_mut(app);
        f.focus = row;
        f.line_mut().is_some()
    }

    fn keys(dir: &Path, stem: &str) -> (PathBuf, PathBuf) {
        #[allow(deprecated)]
        let sk = ::age::x25519::Identity::generate();
        let sec = sk.to_string();
        let kp = dir.join(format!("{stem}.key"));
        let pp = dir.join(format!("{stem}.pub"));
        fs::write(&kp, format!("{}\n", sec.expose_secret())).unwrap();
        fs::write(&pp, format!("{}\n", sk.to_public())).unwrap();
        (kp, pp)
    }

    fn pack_age(srcs: &[PathBuf], target: &Path, fmt: Format, pub_path: &Path) {
        let (p, c) = Default::default();
        archive::pack(
            srcs,
            target,
            PackOptions {
                format: fmt,
                level: 6,
                extreme: false,
                age_pub: Some(pub_path.to_owned()),
                password: None,
            },
            &p,
            &c,
        )
        .unwrap();
    }

    fn make_zip(path: &Path, inner: &str, data: &[u8]) {
        let f = fs::File::create(path).unwrap();
        let mut z = zip::ZipWriter::new(f);
        let o = zip::write::SimpleFileOptions::default();
        z.start_file(inner, o).unwrap();
        z.write_all(data).unwrap();
        z.finish().unwrap();
    }

    fn open_with_key(file: &Path, key_path: &Path) -> Archive {
        let (p, c) = Default::default();
        let ids = Arc::new(AgeIdentities::from_file(key_path).unwrap());
        Archive::open_with_age(file, Some(ids), &p, &c).unwrap()
    }

    fn count_dir(p: &Path) -> usize {
        fs::read_dir(p).map_or(0, Iterator::count)
    }

    #[test]
    fn history_step_walks_both_ways_and_stops() {
        let hist: Vec<PathBuf> = ["new", "mid", "old"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        let p = |s: &str| Some(PathBuf::from(s));
        assert_eq!(history_step(&hist, Path::new("other"), true), p("new"));
        assert_eq!(history_step(&hist, Path::new("other"), false), None);
        assert_eq!(history_step(&hist, Path::new("new"), true), p("mid"));
        assert_eq!(history_step(&hist, Path::new("mid"), true), p("old"));
        assert_eq!(history_step(&hist, Path::new("old"), true), None);
        assert_eq!(history_step(&hist, Path::new("old"), false), p("mid"));
        assert_eq!(history_step(&hist, Path::new("new"), false), None);
        assert_eq!(history_step(&[], Path::new(""), true), None);
    }

    #[test]
    fn start_dir_uses_existing_parent_or_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let sub = tmp.path().join("sub");
        fs::create_dir(&sub).unwrap();
        let fallback = tmp.path();
        assert_eq!(start_dir(&sub.to_string_lossy(), fallback), sub);
        let f = sub.join("k.pub");
        assert_eq!(start_dir(&f.to_string_lossy(), fallback), sub);
        let missing = sub.join("gone/deep/k.pub");
        assert_eq!(start_dir(&missing.to_string_lossy(), fallback), fallback);
        assert_eq!(start_dir("", fallback), fallback);
    }

    #[test]
    fn pack_age_type_narrowing_suffixes_levels_and_auto_name() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("report.txt"), "body").unwrap();
        fs::create_dir(tmp.path().join("d")).unwrap();
        let mut app = two_panels(tmp.path(), tmp.path());
        settle(&mut app);
        cursor_on(&mut app, "report.txt");
        alt_f5(&mut app);
        assert!(!pack_form(&app).age);
        assert_eq!(pack_form(&app).type_labels().len(), 9);

        // checking age from zip switches Type to tar.gz and focuses Age checkbox (row 6)
        app.pack_click(PackClick::ToggleAge);
        assert!(pack_form(&app).age);
        assert_eq!(pack_form(&app).focus, 6);
        assert_eq!(pack_form(&app).type_labels(), ["tar.gz", "tar.xz", "none"]);
        assert_eq!(pack_form(&app).suffix(), ".tar.gz.age");
        assert!(pack_form(&app).level_labels().is_some());
        assert_eq!(pack_form(&app).level_idx, 2);

        // focus order with Level and age shown (password field 5 hidden): 0,1,2,3,4,6,7
        app.pack_click(PackClick::Focus(0));
        for want in [1, 2, 3, 4, 6, 7, 7] {
            key(&mut app, KeyCode::Tab);
            assert_eq!(pack_form(&app).focus, want);
        }
        for want in [6, 4, 3, 2, 1, 0, 0] {
            key(&mut app, KeyCode::BackTab);
            assert_eq!(pack_form(&app).focus, want);
        }

        // none: .age suffix, no Compression row, auto name becomes full file name
        app.pack_click(PackClick::Type(age_type_pos(&app, "none")));
        assert_eq!(pack_form(&app).suffix(), ".age");
        assert!(pack_form(&app).level_labels().is_none());
        assert_eq!(pack_form(&app).name.text, "report.txt");
        assert_eq!(pack_form(&app).pack_options().format, Format::SingleAge);

        // Tab skips hidden Level 3 on none: 1 -> 2 -> 4
        app.pack_click(PackClick::Focus(1));
        key(&mut app, KeyCode::Tab);
        assert_eq!(pack_form(&app).focus, 2);
        key(&mut app, KeyCode::Tab);
        assert_eq!(pack_form(&app).focus, 4);

        // manual name survives leaving none
        app.pack_click(PackClick::Focus(0));
        app.set_line("custom".into(), 6);
        app.pack_click(PackClick::Type(age_type_pos(&app, "tar.xz")));
        assert_eq!(pack_form(&app).name.text, "custom");
        assert_eq!(pack_form(&app).suffix(), ".tar.xz.age");
        assert_eq!(pack_form(&app).level_idx, 1);

        // xz level -9e survives toggling age off and back on (inner Type kept)
        app.pack_click(PackClick::Level(3));
        assert_eq!(pack_form(&app).pack_options().level, 9);
        assert!(pack_form(&app).pack_options().extreme);
        app.pack_click(PackClick::Age(false));
        assert!(!pack_form(&app).age);
        assert_eq!(pack_form(&app).suffix(), ".tar.xz");
        assert_eq!(pack_form(&app).pack_options().level, 9);
        assert!(pack_form(&app).pack_options().extreme);
        assert_eq!(
            pack_form(&app).pack_options().format,
            Format::Tar(Codec::Xz)
        );
        app.pack_click(PackClick::ToggleAge);
        assert!(pack_form(&app).age);
        assert_eq!(pack_form(&app).suffix(), ".tar.xz.age");
        assert_eq!(pack_form(&app).pack_options().level, 9);
        assert!(pack_form(&app).pack_options().extreme);

        // none -> uncheck age switches inner Type to zip
        app.pack_click(PackClick::Type(age_type_pos(&app, "none")));
        app.pack_click(PackClick::Age(false));
        assert_eq!(pack_form(&app).suffix(), ".zip");
        assert_eq!(pack_form(&app).pack_options().format, Format::Zip);

        // line_mut only on text rows (password only while password on, pub_key only while age on)
        assert!(pack_line_mut_is_some(&mut app, 0));
        assert!(pack_line_mut_is_some(&mut app, 2));
        for r in [1, 3, 4, 5, 6, 7] {
            assert!(
                !pack_line_mut_is_some(&mut app, r),
                "row {r} should not edit"
            );
        }
        app.pack_click(PackClick::ToggleAge);
        assert!(pack_line_mut_is_some(&mut app, 7));
        assert!(!pack_line_mut_is_some(&mut app, 5));

        // directory selection: age list has tar.gz and tar.xz only (no none)
        cursor_on(&mut app, "d");
        alt_f5(&mut app);
        app.pack_click(PackClick::ToggleAge);
        assert_eq!(pack_form(&app).type_labels(), ["tar.gz", "tar.xz"]);
        assert_eq!(pack_form(&app).suffix(), ".tar.gz.age");
    }

    #[test]
    fn pack_age_checkbox_keyboard_toggles_and_focus_guards() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("d")).unwrap();
        let mut app = two_panels(tmp.path(), tmp.path());
        settle(&mut app);
        cursor_on(&mut app, "d");
        alt_f5(&mut app);

        app.pack_click(PackClick::Focus(7)); // Public key hidden when age off
        assert_eq!(pack_form(&app).focus, 0);
        app.pack_click(PackClick::Focus(6));
        assert_eq!(pack_form(&app).focus, 6);
        key(&mut app, KeyCode::Char(' '));
        assert!(pack_form(&app).age);
        assert_eq!(pack_form(&app).focus, 6);
        key(&mut app, KeyCode::Left);
        assert!(!pack_form(&app).age);
        key(&mut app, KeyCode::Right);
        assert!(pack_form(&app).age);
        with(&mut app, KeyCode::Left, KeyModifiers::CONTROL);
        assert!(pack_form(&app).age, "Ctrl+Left must not toggle checkbox");

        app.pack_click(PackClick::Focus(7));
        assert_eq!(pack_form(&app).focus, 7);
        pack_form_mut(&mut app).set_age(false);
        assert_eq!(pack_form(&app).focus, 6);
    }

    #[test]
    fn pack_picker_queue_history_and_paste() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("report.txt"), "x").unwrap();
        let pk = tmp.path().join("picked.pub");
        let pk2 = tmp.path().join("picked2.pub");
        let mut app = two_panels(tmp.path(), tmp.path());
        settle(&mut app);
        cursor_on(&mut app, "report.txt");
        alt_f5(&mut app);
        app.pack_click(PackClick::ToggleAge);

        // F2 on File name does not pop queue
        app.age_file_picks.push_back(Some(pk.clone()));
        app.pack_click(PackClick::Focus(0));
        key(&mut app, KeyCode::F(2));
        assert_eq!(app.age_file_picks.len(), 1);
        assert_eq!(pack_form(&app).pub_key.text, "");

        // F2 on Public key pops scripted path
        app.pack_click(PackClick::Focus(7));
        key(&mut app, KeyCode::F(2));
        assert_eq!(pack_form(&app).pub_key.text, pk.to_string_lossy());
        assert!(app.age_file_picks.is_empty());

        // scripted None (user cancel) leaves field unchanged
        app.age_file_picks.push_back(None);
        key(&mut app, KeyCode::F(2));
        assert_eq!(pack_form(&app).pub_key.text, pk.to_string_lossy());
        assert!(app.age_file_picks.is_empty());

        // Browse click works from any focus row
        app.pack_click(PackClick::Focus(0));
        app.age_file_picks.push_back(Some(pk2.clone()));
        app.pack_click(PackClick::BrowseKey);
        assert_eq!(pack_form(&app).pub_key.text, pk2.to_string_lossy());
        assert_eq!(pack_form(&app).focus, 7);

        // pub history: prefill newest, Ctrl+Down older / Ctrl+Up newer, dropdown pick
        app.age_pub_hist = vec![pk.clone(), pk2.clone()];
        alt_f5(&mut app);
        assert_eq!(pack_form(&app).pub_key.text, pk2.to_string_lossy());
        app.pack_click(PackClick::ToggleAge);
        app.pack_click(PackClick::Focus(7));
        with(&mut app, KeyCode::Down, KeyModifiers::CONTROL);
        assert_eq!(pack_form(&app).pub_key.text, pk.to_string_lossy());
        with(&mut app, KeyCode::Down, KeyModifiers::CONTROL);
        assert_eq!(pack_form(&app).pub_key.text, pk.to_string_lossy());
        with(&mut app, KeyCode::Up, KeyModifiers::CONTROL);
        assert_eq!(pack_form(&app).pub_key.text, pk2.to_string_lossy());
        with(&mut app, KeyCode::Up, KeyModifiers::CONTROL);
        assert_eq!(pack_form(&app).pub_key.text, pk2.to_string_lossy());
        app.pack_click(PackClick::PickPubHistory(0));
        assert_eq!(pack_form(&app).pub_key.text, pk2.to_string_lossy());
        app.pack_click(PackClick::PickPubHistory(99));
        assert_eq!(pack_form(&app).pub_key.text, pk2.to_string_lossy());

        // paste / set_line reach pub_key, never list_filter; set_line Null clears error
        pack_form_mut(&mut app).error = Some("old".into());
        app.set_line("abc".into(), 3);
        assert_eq!(pack_form(&app).error, None);
        assert_eq!(pack_form(&app).pub_key.text, "abc");
        assert_eq!(pack_form(&app).pub_key.cur, 3);
        app.on_paste("def".into());
        assert_eq!(pack_form(&app).pub_key.text, "abcdef");
        assert!(!app.list_filter.editing && app.list_filter.line.text.is_empty());
        // on non-text row paste does not fall into panel filter
        app.pack_click(PackClick::Focus(1));
        app.on_paste("zzz".into());
        assert_eq!(pack_form(&app).pub_key.text, "abcdef");
        assert!(app.list_filter.line.text.is_empty());
    }

    #[test]
    fn age_key_dialog_keys_picker_and_cancel_save_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dst).unwrap();
        let (k1, p1) = keys(tmp.path(), "k1");
        let txt = src.join("report.txt");
        fs::write(&txt, b"hello").unwrap();
        let arc = src.join("report.txt.age");
        pack_age(&[txt], &arc, Format::SingleAge, &p1);

        let mut app = two_panels(&src, &dst);
        settle(&mut app);
        app.config_dir = Some(tmp.path().join("cfg"));
        settings::save(
            &tmp.path().join("cfg/settings"),
            &[("zoom".to_owned(), "1.0".into())],
        )
        .unwrap();
        let before = fs::read(tmp.path().join("cfg/settings")).unwrap();

        cursor_on(&mut app, "report.txt.age");
        key(&mut app, KeyCode::Enter);
        assert_eq!(age_form(&app).focus, 0);
        assert!(!age_form(&app).has_folder());
        assert_eq!(age_form(&app).ok_label(), "Open");
        assert!(app.footer_active());
        assert_eq!(app.footer_keys(), &AGE_OPEN_FOOTER);
        for bar in [
            ModBar::Shift,
            ModBar::Alt,
            ModBar::Ctrl,
            ModBar::AltShift,
            ModBar::CtrlShift,
        ] {
            assert!(app.footer_bar(bar).is_empty());
        }

        // F1 works via takes_f1 -> help_text for AgeKey
        key(&mut app, KeyCode::F(1));
        assert!(app.help);
        assert_eq!(
            app.help_text(),
            ("Help: decrypt age", crate::fmt::HELP_AGE_KEY)
        );
        key(&mut app, KeyCode::F(1));
        assert!(!app.help);

        // empty key inline error, single row focus stays 0 on all nav keys
        key(&mut app, KeyCode::Enter);
        assert!(
            age_form(&app)
                .error
                .as_deref()
                .is_some_and(|e| e.contains("required"))
        );
        for c in [KeyCode::Tab, KeyCode::Down, KeyCode::Up, KeyCode::BackTab] {
            key(&mut app, c);
            assert_eq!(age_form(&app).focus, 0);
        }

        // picker on key row + cancel picker
        app.age_file_picks.push_back(Some(k1.clone()));
        key(&mut app, KeyCode::F(2));
        assert_eq!(age_form(&app).key.text, k1.to_string_lossy());
        app.age_file_picks.push_back(None);
        key(&mut app, KeyCode::F(2));
        assert_eq!(age_form(&app).key.text, k1.to_string_lossy());

        // Esc saves nothing (history and settings untouched)
        key(&mut app, KeyCode::Esc);
        assert!(matches!(app.mode, Mode::Normal));
        assert_eq!(fs::read(tmp.path().join("cfg/settings")).unwrap(), before);
        assert!(app.age_key_hist.is_empty());

        // F10 also closes without saving; Cancel button path sends Esc
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::F(10));
        assert!(matches!(app.mode, Mode::Normal));
        key(&mut app, KeyCode::Enter);
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(matches!(app.mode, Mode::Normal));
        assert_eq!(fs::read(tmp.path().join("cfg/settings")).unwrap(), before);
    }

    #[test]
    fn age_open_wrong_key_retry_then_view_f5_reload_and_exit() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dst).unwrap();
        let (k1, p1) = keys(tmp.path(), "k1");
        let (k2, _p2) = keys(tmp.path(), "k2");
        let d = src.join("d");
        fs::create_dir(&d).unwrap();
        fs::write(d.join("f.txt"), b"hello age view").unwrap();
        let arc = src.join("box.tar.gz.age");
        pack_age(
            std::slice::from_ref(&d),
            &arc,
            Format::TarAge(Codec::Gz),
            &p1,
        );
        let raw = b"raw single body";
        let note = src.join("note.txt");
        fs::write(&note, raw).unwrap();
        let note_age = src.join("note.txt.age");
        pack_age(&[note], &note_age, Format::SingleAge, &p1);

        let mut app = two_panels(&src, &dst);
        settle(&mut app);
        cursor_on(&mut app, "box.tar.gz.age");

        // F3 on unopened .age does NOT ask key or open archive panel
        key(&mut app, KeyCode::F(3));
        assert!(!matches!(app.mode, Mode::AgeKey(_)));
        assert!(app.panels[0].archive().is_none());
        key(&mut app, KeyCode::Esc);
        app.tick();

        // Enter opens key prompt; wrong key fails inline and nothing opens
        cursor_on(&mut app, "box.tar.gz.age");
        key(&mut app, KeyCode::Enter);
        assert!(matches!(
            age_form(&app).purpose,
            AgeKeyPurpose::Open { side: 0 }
        ));
        app.set_line(k2.to_string_lossy().into_owned(), 0);
        key(&mut app, KeyCode::Enter);
        assert!(
            matches!(app.mode, Mode::Work(_)),
            "precheck must run in worker"
        );
        wait(&mut app);
        assert!(
            matches!(&app.mode, Mode::AgeKey(f) if f.error.as_deref().is_some_and(|e| e.contains("box.tar.gz.age")))
        );
        assert!(app.panels[0].archive().is_none());
        assert!(app.age_key_hist.is_empty());

        // fixing key via set_line clears error; Enter opens decrypted panel
        app.set_line(k1.to_string_lossy().into_owned(), 0);
        assert_eq!(age_form(&app).error, None);
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        settle(&mut app);
        assert!(
            matches!(app.mode, Mode::Normal),
            "open failed: {:?}",
            std::mem::discriminant(&app.mode)
        );
        assert!(app.panels[0].archive().is_some());
        assert_eq!(app.age_key_hist, vec![k1.clone()]);

        // navigate to d/f.txt and view with F3
        app.panels[0].set_cursor(cursor_row(&app, "d"));
        key(&mut app, KeyCode::Enter);
        assert!(app.panels[0].archive().is_some());
        app.panels[0].set_cursor(cursor_row(&app, "f.txt"));
        key(&mut app, KeyCode::F(3));
        wait(&mut app);
        assert!(
            matches!(app.mode, Mode::View { .. }),
            "F3 did not open viewer"
        );
        assert_eq!(
            fs::read(app.view_tmp.as_ref().unwrap().path().join("f.txt")).unwrap(),
            b"hello age view"
        );
        key(&mut app, KeyCode::Esc);
        app.tick();
        assert!(app.view_tmp.is_none());
        assert!(app.panels[0].archive().is_some());

        // Ctrl+R inside open .age panel does not re-prompt for key
        with(&mut app, KeyCode::Char('r'), KeyModifiers::CONTROL);
        settle(&mut app);
        assert!(matches!(app.mode, Mode::Normal));
        assert!(app.panels[0].archive().is_some());

        // F5 copies decrypted file out to other panel
        let f_row = app.panels[0]
            .entries()
            .iter()
            .position(|e| e.name == "f.txt")
            .unwrap();
        app.panels[0].set_cursor(f_row);
        key(&mut app, KeyCode::F(5));
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        settle(&mut app);
        assert_eq!(fs::read(dst.join("f.txt")).unwrap(), b"hello age view");

        // Backspace back out to real parent directory
        for _ in 0..5 {
            if app.panels[0].archive().is_none() {
                break;
            }
            key(&mut app, KeyCode::Backspace);
            settle(&mut app);
        }
        assert!(app.panels[0].archive().is_none());
        assert_eq!(app.panels[0].path(), src);

        // Right arrow on .age prompts key; prefilled newest saved identity path works
        cursor_on(&mut app, "box.tar.gz.age");
        key(&mut app, KeyCode::Right);
        assert_eq!(age_form(&app).key.text, k1.to_string_lossy());
        key(&mut app, KeyCode::Esc);

        // Ctrl+Right opens in the other panel after key confirm
        cursor_on(&mut app, "box.tar.gz.age");
        with(&mut app, KeyCode::Right, KeyModifiers::CONTROL);
        assert!(matches!(
            age_form(&app).purpose,
            AgeKeyPurpose::Open { side: 1 }
        ));
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        settle(&mut app);
        assert!(app.panels[1].archive().is_some());

        // single .age opens as one file and views raw content
        app.panels[0].set_cursor(0);
        cursor_on(&mut app, "note.txt.age");
        key(&mut app, KeyCode::Enter);
        assert_eq!(age_form(&app).key.text, k1.to_string_lossy());
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        settle(&mut app);
        assert!(app.panels[0].archive().is_some());
        app.panels[0].set_cursor(cursor_row(&app, "note.txt"));
        key(&mut app, KeyCode::F(3));
        wait(&mut app);
        assert!(matches!(app.mode, Mode::View { .. }));
    }

    #[test]
    fn age_alt_f6_mixed_batch_precheck_and_unpack_destinations() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dst).unwrap();
        let (k1, p1) = keys(tmp.path(), "k1");
        let (k2, p2) = keys(tmp.path(), "k2");
        let both_key = tmp.path().join("both.key");
        fs::write(
            &both_key,
            format!(
                "{}\n{}\n",
                fs::read_to_string(&k1).unwrap(),
                fs::read_to_string(&k2).unwrap()
            ),
        )
        .unwrap();

        // plain zip first in sorted order: proves failed precheck stops it before unpacking too
        make_zip(&src.join("00-plain.zip"), "z.txt", b"z body");
        let a_dir = tmp.path().join("a");
        fs::create_dir(&a_dir).unwrap();
        fs::write(a_dir.join("a.txt"), b"a body").unwrap();
        pack_age(
            &[a_dir],
            &src.join("01-a.tar.gz.age"),
            Format::TarAge(Codec::Gz),
            &p1,
        );
        let b_file = tmp.path().join("b.txt");
        fs::write(&b_file, b"b body").unwrap();
        pack_age(
            &[b_file],
            &src.join("02-b.tar.xz.age"),
            Format::TarAge(Codec::Xz),
            &p2,
        );
        let n_file = tmp.path().join("notes.txt");
        fs::write(&n_file, b"note body").unwrap();
        pack_age(
            &[n_file],
            &src.join("notes.txt.age"),
            Format::SingleAge,
            &p1,
        );
        let d_dir = src.join("d");
        fs::create_dir(&d_dir).unwrap();
        fs::write(d_dir.join("f.txt"), b"f body").unwrap();
        pack_age(
            &[d_dir],
            &src.join("Logs.tar.gz.age"),
            Format::TarAge(Codec::Gz),
            &p1,
        );

        let mut app = two_panels(&src, &dst);
        settle(&mut app);
        for name in ["00-plain.zip", "01-a.tar.gz.age", "02-b.tar.xz.age"] {
            cursor_on(&mut app, name);
            key(&mut app, KeyCode::Insert);
        }
        with(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        assert_eq!(age_form(&app).focus, 0);
        assert!(age_form(&app).has_folder());
        assert_eq!(age_form(&app).ok_label(), "Unpack");
        assert_eq!(app.footer_keys(), &AGE_UNPACK_FOOTER);
        assert_eq!(age_form(&app).folder.text, dst.to_string_lossy());
        for (c, want) in [
            (KeyCode::Tab, 1),
            (KeyCode::Tab, 1),
            (KeyCode::BackTab, 0),
            (KeyCode::Up, 0),
        ] {
            key(&mut app, c);
            assert_eq!(age_form(&app).focus, want);
        }
        // paste into focused Folder row reaches folder, not key or filter
        key(&mut app, KeyCode::Tab);
        app.on_paste("".into()); // no-op paste
        assert_eq!(age_form(&app).folder.text, dst.to_string_lossy());
        key(&mut app, KeyCode::BackTab);

        // wrong for item #2: inline error names it, NOTHING extracted (not even 00-plain.zip)
        app.set_line(k1.to_string_lossy().into_owned(), 0);
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(
            matches!(&app.mode, Mode::AgeKey(f) if f.error.as_deref().is_some_and(|e| e.contains("02-b.tar.xz.age"))),
            "expected inline error naming failing second .age"
        );
        assert_eq!(count_dir(&dst), 0);
        assert!(app.age_key_hist.is_empty());

        // bad folder: inline error
        app.set_line(both_key.to_string_lossy().into_owned(), 0);
        app.age_key_click(AgeKeyClick::Focus(1));
        assert_eq!(age_form(&app).focus, 1);
        app.set_line(String::new(), 0);
        key(&mut app, KeyCode::Enter);
        assert!(
            matches!(&app.mode, Mode::AgeKey(f) if f.error.as_deref() == Some("Folder is empty"))
        );

        // combined identity key file matching both archives: unpacks all three into dst
        app.age_key_click(AgeKeyClick::PickKeyHistory(0)); // history empty -> ignored
        if let Mode::AgeKey(f) = &mut app.mode {
            f.focus = 1;
        }
        app.set_line(dst.to_string_lossy().into_owned(), 0);
        if let Mode::AgeKey(f) = &mut app.mode {
            f.focus = 0;
        }
        app.set_line(both_key.to_string_lossy().into_owned(), 0);
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        settle(&mut app);
        assert!(matches!(app.mode, Mode::Normal), "batch unpack failed");
        assert_eq!(fs::read(dst.join("z.txt")).unwrap(), b"z body");
        assert_eq!(fs::read(dst.join("a/a.txt")).unwrap(), b"a body");
        assert_eq!(fs::read(dst.join("b.txt")).unwrap(), b"b body");
        assert_eq!(app.age_key_hist, vec![both_key.clone()]);

        // Alt+Shift+F6 and Alt+F6 relative folder on a fresh app (no marks carried over)
        let mut app2 = two_panels(&src, &dst);
        settle(&mut app2);
        app2.age_key_hist = vec![k1.clone()];
        cursor_on(&mut app2, "notes.txt.age");
        with(&mut app2, KeyCode::F(6), KeyModifiers::ALT);
        assert!(age_form(&app2).has_folder());
        assert_eq!(age_form(&app2).key.text, k1.to_string_lossy());
        if let Mode::AgeKey(f) = &mut app2.mode {
            f.focus = 1;
        }
        app2.set_line("sub/inner".into(), 0);
        key(&mut app2, KeyCode::Enter);
        wait(&mut app2);
        settle(&mut app2);
        assert_eq!(
            fs::read(src.join("sub/inner/notes.txt")).unwrap(),
            b"note body"
        );
        assert!(src.join("notes.txt.age").exists());

        // Alt+Shift+F6 on single .age -> key-only dialog -> <stem>/notes.txt
        cursor_on(&mut app2, "notes.txt.age");
        with(
            &mut app2,
            KeyCode::F(6),
            KeyModifiers::ALT | KeyModifiers::SHIFT,
        );
        assert!(!age_form(&app2).has_folder());
        assert_eq!(age_form(&app2).ok_label(), "Unpack");
        key(&mut app2, KeyCode::Enter);
        wait(&mut app2);
        settle(&mut app2);
        assert_eq!(
            fs::read(src.join("notes.txt/notes.txt")).unwrap(),
            b"note body"
        );

        // Alt+Shift+F6 on tar.gz.age -> <stem>/d/f.txt; second run refuses existing
        cursor_on(&mut app2, "Logs.tar.gz.age");
        with(
            &mut app2,
            KeyCode::F(6),
            KeyModifiers::ALT | KeyModifiers::SHIFT,
        );
        key(&mut app2, KeyCode::Enter);
        wait(&mut app2);
        settle(&mut app2);
        assert_eq!(fs::read(src.join("Logs/d/f.txt")).unwrap(), b"f body");
        assert!(src.join("Logs.tar.gz.age").exists());
        assert_eq!(app2.age_key_hist, vec![k1]); // dedup: never duplicated on repeat confirm

        cursor_on(&mut app2, "Logs.tar.gz.age");
        with(
            &mut app2,
            KeyCode::F(6),
            KeyModifiers::ALT | KeyModifiers::SHIFT,
        );
        key(&mut app2, KeyCode::Enter);
        wait(&mut app2);
        assert!(
            matches!(&app2.mode, Mode::Message(m) if m.contains("exists")),
            "expected exists message"
        );
    }

    #[test]
    fn pack_age_confirm_validates_pub_and_saves_inner_format() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dst).unwrap();
        let (k1, p1) = keys(tmp.path(), "k1");
        let bad_pub = tmp.path().join("bad.pub");
        fs::write(&bad_pub, "TOP_SECRET_PUB_LEAK\n").unwrap();
        let d = src.join("d");
        fs::create_dir(&d).unwrap();
        fs::write(d.join("f.txt"), b"age packed body").unwrap();

        let mut app = two_panels(&src, &dst);
        settle(&mut app);
        app.config_dir = Some(tmp.path().join("cfg"));
        cursor_on(&mut app, "d");
        alt_f5(&mut app);
        app.pack_click(PackClick::ToggleAge);
        assert_eq!(pack_form(&app).suffix(), ".tar.gz.age");

        // missing public key path -> inline error, nothing written or spawned
        key(&mut app, KeyCode::Enter);
        assert!(
            matches!(&app.mode, Mode::Pack(f) if f.error.as_deref().is_some_and(|e| e.contains("Public key")))
        );
        assert_eq!(count_dir(&dst), 0);

        // garbage public key -> line-number error without contents; settings not written
        app.pack_click(PackClick::Focus(7));
        app.set_line(bad_pub.to_string_lossy().into_owned(), 0);
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        match &app.mode {
            Mode::Pack(f) => {
                let e = f.error.as_deref().unwrap_or_default();
                assert!(e.contains("line 1"), "{e}");
                assert!(!e.contains("TOP_SECRET_PUB_LEAK"), "{e}");
            }
            _ => panic!("expected Mode::Pack error"),
        }
        assert_eq!(count_dir(&dst), 0);
        assert!(!tmp.path().join("cfg/settings").exists());

        // directory as public key -> inline error
        app.pack_click(PackClick::Focus(7));
        app.set_line(tmp.path().to_string_lossy().into_owned(), 0);
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(matches!(&app.mode, Mode::Pack(f) if f.error.is_some()));
        assert_eq!(count_dir(&dst), 0);

        // valid public key -> .tar.gz.age written, inner pack_format saved, age_pub saved once
        app.pack_click(PackClick::Focus(7));
        app.set_line(p1.to_string_lossy().into_owned(), 0);
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        settle(&mut app);
        assert!(matches!(app.mode, Mode::Normal), "pack failed");
        let target = dst.join("d.tar.gz.age");
        assert!(target.is_file());
        assert!(Archive::open(&target, &Default::default(), &Default::default()).is_err());
        let a = open_with_key(&target, &k1);
        let out = tmp.path().join("check-out");
        a.unpack(&out, &Default::default(), &Default::default())
            .unwrap();
        assert_eq!(fs::read(out.join("d/f.txt")).unwrap(), b"age packed body");
        assert!(app.pack_format == ".tar.gz");
        assert_eq!(app.age_pub_hist, vec![p1.clone()]);
        app.save_session().unwrap();
        let kv = settings::load(&tmp.path().join("cfg/settings")).unwrap();
        assert_eq!(kv.iter().filter(|(k, _)| k == "age_pub").count(), 1);
        assert_eq!(kv.iter().filter(|(k, _)| k == "pack_format").count(), 1);
        assert!(kv.iter().any(|(k, v)| k == "pack_format" && v == ".tar.gz"));

        // next Alt+F5: age unchecked, inner tar.gz preselected, pub prefilled
        cursor_on(&mut app, "d");
        alt_f5(&mut app);
        assert!(!pack_form(&app).age);
        assert_eq!(pack_form(&app).suffix(), ".tar.gz");
        assert_eq!(pack_form(&app).pub_key.text, p1.to_string_lossy());

        // single file none + age -> report.txt.age, inner pack_format saved as .zip
        fs::write(src.join("report.txt"), b"single raw").unwrap();
        key(&mut app, KeyCode::Esc);
        cursor_on(&mut app, "report.txt");
        alt_f5(&mut app);
        app.pack_click(PackClick::ToggleAge);
        app.pack_click(PackClick::Type(age_type_pos(&app, "none")));
        assert_eq!(pack_form(&app).name.text, "report.txt");
        assert_eq!(pack_form(&app).suffix(), ".age");
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        settle(&mut app);
        assert!(matches!(app.mode, Mode::Normal), "none age pack failed");
        assert!(dst.join("report.txt.age").is_file());
        let sa = open_with_key(&dst.join("report.txt.age"), &k1);
        assert_eq!(sa.items[0].path, "report.txt");
        assert_eq!(app.pack_format, ".zip");
        let (_t, f) = sa
            .extract_temp(
                "report.txt",
                u64::MAX,
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
        assert_eq!(fs::read(f).unwrap(), b"single raw");
    }

    #[cfg(unix)] // non-UTF-8 OsStr bytes
    #[test]
    fn non_utf8_key_paths_survive_picker_history_prefill_and_roundtrip() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let tmp = tempfile::tempdir().unwrap();
        if fs::write(tmp.path().join(OsStr::from_bytes(b"probe\xff")), b"x").is_err() {
            return; // APFS refuses non-UTF-8 names
        }
        let (k1, p1) = keys(tmp.path(), "k1");
        let (k2, _p2) = keys(tmp.path(), "k2");
        let weird_pub = tmp.path().join(OsStr::from_bytes(b"pub-\xff.bin"));
        let weird_key = tmp.path().join(OsStr::from_bytes(b"key-\xff.bin"));
        fs::copy(&p1, &weird_pub).unwrap();
        fs::copy(&k1, &weird_key).unwrap();
        let weird_key2 = tmp.path().join(OsStr::from_bytes(b"key2-\xfe.bin"));
        fs::copy(&k2, &weird_key2).unwrap();

        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dst).unwrap();
        fs::write(src.join("doc.txt"), b"weird key path body").unwrap();
        let mut app = two_panels(&src, &dst);
        app.config_dir = Some(tmp.path().join("cfg"));
        settle(&mut app);

        // prefill from age_pub_hist keeps exact PathBuf even though text is lossy
        // (age_pub_hist oldest first: newest is weird_pub)
        app.age_pub_hist = vec![weird_key2.clone(), weird_pub.clone()];
        cursor_on(&mut app, "doc.txt");
        alt_f5(&mut app);
        app.pack_click(PackClick::ToggleAge);
        assert_eq!(pack_form(&app).pub_key_source(), weird_pub);
        app.set_caret(2);
        assert_eq!(
            pack_form(&app).pub_key_source(),
            weird_pub,
            "caret move kept exact path"
        );

        // Ctrl+Down / Ctrl+Up history stepping keeps exact paths (pub_hist newest first)
        app.pack_click(PackClick::Focus(7));
        with(&mut app, KeyCode::Down, KeyModifiers::CONTROL);
        assert_eq!(pack_form(&app).pub_key_source(), weird_key2);
        with(&mut app, KeyCode::Up, KeyModifiers::CONTROL);
        assert_eq!(pack_form(&app).pub_key_source(), weird_pub);

        // dropdown click selection keeps exact PathBuf
        app.pack_click(PackClick::PickPubHistory(1));
        assert_eq!(pack_form(&app).pub_key_source(), weird_key2);
        app.pack_click(PackClick::PickPubHistory(0));
        assert_eq!(pack_form(&app).pub_key_source(), weird_pub);

        // manual edit to a different string switches source to typed text
        app.set_line("other.pub".into(), 0);
        assert_eq!(pack_form(&app).pub_key_source(), PathBuf::from("other.pub"));
        with(&mut app, KeyCode::Down, KeyModifiers::CONTROL);
        assert_eq!(pack_form(&app).pub_key_source(), weird_pub); // Ctrl+Down from unlisted picks newest

        // picker result sets exact path and packs successfully despite lossy display
        app.age_file_picks.push_back(Some(weird_pub.clone()));
        app.pack_click(PackClick::BrowseKey);
        assert_eq!(pack_form(&app).pub_key_source(), weird_pub);
        app.pack_click(PackClick::Focus(2));
        app.set_line(src.to_string_lossy().into_owned(), 0);
        app.pack_click(PackClick::Focus(0));
        assert_eq!(pack_form(&app).name.text, "doc");
        // keep file name doc.txt.age (age none output doc.txt.age) and select age none
        let none_pos = pack_form(&app)
            .type_labels()
            .iter()
            .position(|l| *l == "none")
            .unwrap();
        app.pack_click(PackClick::Type(none_pos));
        app.pack_click(PackClick::Focus(0));
        app.set_line("doc.txt".into(), 0);
        key(&mut app, KeyCode::F(4)); // F4 footer alias for Pack also works
        wait(&mut app);
        settle(&mut app);
        assert!(
            matches!(app.mode, Mode::Normal),
            "pack with weird pub failed"
        );
        assert!(app.age_pub_hist.contains(&weird_pub));

        // age_prompt_open prefill from age_key_hist keeps exact non-UTF-8 identity path
        app.age_key_hist = vec![weird_key.clone()];
        cursor_on(&mut app, "doc.txt.age");
        key(&mut app, KeyCode::Enter);
        assert!(matches!(&app.mode, Mode::AgeKey(_)));
        assert_eq!(age_form(&app).key_source(), weird_key);
        app.set_caret(3);
        assert_eq!(
            age_form(&app).key_source(),
            weird_key,
            "caret move kept exact path"
        );
        // history dropdown selection (two history entries) keeps exact PathBuf
        app.age_key_hist = vec![weird_key2.clone(), weird_key.clone()];
        key(&mut app, KeyCode::Esc);
        key(&mut app, KeyCode::Enter);
        app.age_key_click(AgeKeyClick::PickKeyHistory(0));
        assert_eq!(age_form(&app).key_source(), weird_key); // newest-first snapshot: index 0 = last = weird_key
        app.age_key_click(AgeKeyClick::PickKeyHistory(1));
        assert_eq!(age_form(&app).key_source(), weird_key2);

        // manual edit of identity key falls back to typed text
        app.set_line("other.key".into(), 0);
        assert_eq!(age_form(&app).key_source(), PathBuf::from("other.key"));

        // picker result for identity key opens the packed .age panel
        app.age_file_picks.push_back(Some(weird_key.clone()));
        app.age_key_click(AgeKeyClick::Browse);
        assert_eq!(age_form(&app).key_source(), weird_key);
        key(&mut app, KeyCode::F(4)); // F4 Open alias
        wait(&mut app);
        assert!(
            app.panels[0].archive().is_some(),
            "open .age with weird key failed"
        );
        assert_eq!(
            app.panels[0]
                .entries()
                .iter()
                .filter(|e| !e.is_parent())
                .count(),
            1
        );
    }

    #[test]
    fn age_key_precheck_worker_retains_form_on_error_and_esc_cancel_keeps_history() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dst).unwrap();
        let (k1, p1) = keys(tmp.path(), "k1");
        let (k2, _p2) = keys(tmp.path(), "k2");
        let note = src.join("notes.txt");
        fs::write(&note, b"worker precheck body").unwrap();
        let arc = src.join("notes.txt.age");
        pack_age(&[note], &arc, Format::SingleAge, &p1);

        let mut app = two_panels(&src, &dst);
        settle(&mut app);
        app.config_dir = Some(tmp.path().join("cfg"));
        cursor_on(&mut app, "notes.txt.age");
        key(&mut app, KeyCode::Enter);
        assert!(matches!(app.mode, Mode::AgeKey(_)));

        // Wrong key: key-file/header reads run in worker; error returns to retained form.
        app.set_line(k2.to_string_lossy().into_owned(), 0);
        key(&mut app, KeyCode::Enter);
        assert!(matches!(app.mode, Mode::Work(_)));
        wait(&mut app);
        assert!(
            matches!(&app.mode, Mode::AgeKey(f)
                if f.error.is_some() && f.key.text == k2.to_string_lossy()),
            "expected retained form with inline error"
        );
        assert!(app.age_key_hist.is_empty());
        assert!(!tmp.path().join("cfg/settings").exists());

        // Esc during Checking worker restores clean form without saving keys or unpacking.
        app.set_line(k1.to_string_lossy().into_owned(), 0);
        key(&mut app, KeyCode::Enter);
        assert!(matches!(app.mode, Mode::Work(_)));
        key(&mut app, KeyCode::Esc);
        assert!(matches!(app.mode, Mode::Work(_)));
        wait(&mut app);
        assert!(
            matches!(&app.mode, Mode::AgeKey(f) if f.error.is_none()),
            "cancelled precheck did not return clean retained form"
        );
        assert!(app.age_key_hist.is_empty());
        assert!(app.panels[0].archive().is_none());
        assert!(!tmp.path().join("cfg/settings").exists());
        assert_eq!(count_dir(&dst), 0);
    }

    #[cfg(unix)] // non-UTF-8 folder bytes
    #[test]
    fn age_unpack_keeps_non_utf8_folder_path_unless_text_edited() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let tmp = tempfile::tempdir().unwrap();
        let weird_dst = tmp.path().join(OsStr::from_bytes(b"dest-\xff"));
        if fs::create_dir(&weird_dst).is_err() || fs::write(weird_dst.join("probe"), b"").is_err() {
            return; // APFS refuses non-UTF-8 names
        }
        fs::remove_file(weird_dst.join("probe")).unwrap();
        let src = tmp.path().join("src");
        fs::create_dir(&src).unwrap();
        let (_k1, p1) = keys(tmp.path(), "k1");
        let note = tmp.path().join("notes.txt");
        fs::write(&note, b"non-utf8 folder body").unwrap();
        pack_age(&[note], &src.join("notes.txt.age"), Format::SingleAge, &p1);
        let k1 = tmp.path().join("k1.key");

        let mut app = two_panels(&src, &weird_dst);
        app.age_key_hist = vec![k1.clone()];
        settle(&mut app);
        cursor_on(&mut app, "notes.txt.age");
        with(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        assert_eq!(age_form(&app).folder_source(), weird_dst);
        assert!(age_form(&app).folder.text.contains('\u{fffd}'));
        app.age_key_click(AgeKeyClick::Focus(1));
        app.set_caret(2);
        assert_eq!(
            age_form(&app).folder_source(),
            weird_dst,
            "caret move kept exact path"
        );

        // Editing the text switches to typed text; restoring text restores prefill path.
        app.set_line("typed-dir".into(), 0);
        assert_eq!(age_form(&app).folder_source(), PathBuf::from("typed-dir"));
        app.set_line(weird_dst.to_string_lossy().into_owned(), 0);
        assert_eq!(age_form(&app).folder_source(), weird_dst);

        // Unchanged prefill unpacks into the real non-UTF-8 directory, not its lossy string.
        app.age_key_click(AgeKeyClick::Focus(0));
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        settle(&mut app);
        assert_eq!(
            fs::read(weird_dst.join("notes.txt")).unwrap(),
            b"non-utf8 folder body"
        );
        for e in fs::read_dir(tmp.path()).unwrap() {
            let name = e.unwrap().file_name();
            let bytes = name.as_os_str().as_bytes();
            assert!(
                !bytes.windows(3).any(|w| w == b"\xef\xbf\xbd"),
                "lossy U+FFFD directory created: {name:?}"
            );
        }
    }
}
