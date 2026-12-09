//! App state and key handling, independent of the drawing.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use crate::{KeyCode, KeyEvent, KeyModifiers};
use regex::Regex;
use tc_core::archive::{Archive, Format, TempDir};
use tc_core::cmdline::{self, LineEdit};
use tc_core::edit::Editor;
use tc_core::panel::{EntryFilter, Panel, SortKey};
use tc_core::vfs::Remote;
use tc_core::{Error, hotlist, ops, view::Viewer};
use tc_remote::Prompt;

mod bookmark_edit;
mod bookmarks;
mod browse_sync;
mod compare;
mod config;
mod conn_form;
mod connect;
mod editor;
mod help;
mod link;
mod menu;
mod pack;
mod panel_filter;
mod popular;
mod props;
mod report;
mod tabs;
mod tc_keys;
mod tools;
mod update;
mod widgets;
mod xfer;
pub use bookmark_edit::{BmClick, BookmarkForm, BookmarkRow};
pub use conn_form::{ConnForm, ConnPick};
pub use connect::Connecting;
pub use editor::{Ask, Input, SearchForm, Step};
pub use menu::{
    ENTRY_MENU, FOOTER, MENUS, MenuItem, NCDU_FOOTER, TOOLBAR, TOP_FOOTER, ToolItem, help_action,
    zoom_step,
};
pub use panel_filter::FilterForm;
pub use props::PropsForm;
pub use report::report;
use report::reported;
pub use tools::find::{FindForm, Found, FoundSort};
pub use tools::ncdu::Ncdu;
pub use tools::rename::RenameForm;
use tools::rename::{RenameBatch, rename_rows};
pub use tools::sync::{Sync, SyncForm};
pub use tools::top::Top;
pub use update::{RELEASES, SettingsForm, VERSION};
pub use widgets::{Filter, FormRow, ListRow, list_rows};
use widgets::{
    edit_key, form_checked, form_text, list_nav, paste_line, rows_from_line, rows_to_line,
};
pub use xfer::{FileClip, Job, Xfer};
use xfer::{delete_question, delete_text};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Copy,
    Move,
    Delete,
    /// Shift+F8: delete without the trash.
    Wipe,
    /// Alt+F5: marked entries into a new archive.
    Pack,
    /// Alt+F6: archives into a directory.
    Unpack,
}

impl Op {
    pub fn verb(self) -> &'static str {
        match self {
            Op::Copy => "Copy",
            Op::Move => "Move",
            Op::Delete | Op::Wipe => "Delete",
            Op::Pack => "Pack",
            Op::Unpack => "Unpack",
        }
    }
}

pub enum Mode {
    Normal,
    /// Delete: targets and the question shown.
    Confirm(Op, Vec<PathBuf>, String),
    /// Copy/move: editable destination (a new name for a single item, or a directory).
    Transfer(Op, Vec<PathBuf>, LineEdit),
    Mkdir(LineEdit),
    /// Symlink / hard link (F9 menu): two prompts, target then link path.
    Link(link::LinkAsk),
    /// Shift+F3: name of the file to create (if missing) and edit internally.
    NewFile(LineEdit),
    /// Quick search text (cursor jumps to the next match).
    Search(String),
    /// Panel filter popup (`/`).
    Filter(Box<FilterForm>),
    /// Command line, run with Enter.
    Cmd(LineEdit),
    /// Bookmark list with the selected row.
    Bookmarks(usize),
    /// Shift+F10: the right-click menu of the cursor entry, with the selected row.
    EntryMenu(usize),
    /// Ctrl+Z popular directories with the selected row.
    Popular(usize),
    /// F9 menu bar: open group and selected entry.
    Menu(usize, usize),
    /// Ctrl+Y: what to select, selected row.
    Compare(usize),
    /// Mount points, selected row and the panel Enter jumps.
    Drives(Vec<PathBuf>, usize, usize),
    /// Alt+Down: the active panel's directory history, newest first, and the selected row.
    DirHistory(Vec<PathBuf>, usize),
    Message(String),
    /// Find files form (Ctrl+F): fields and checkboxes, one focused.
    FindForm(FindForm),
    /// Find results, filled live by a worker thread.
    Found(Found),
    /// Multi-rename form (Ctrl+M) with the preview.
    MultiRename(RenameForm),
    /// Sync Dirs (Ctrl+E): options and compare result, filled by a worker thread.
    Sync(Box<Sync>),
    /// Dir Size (ncdu-style) tree, scanned by a worker thread.
    Ncdu(Ncdu),
    /// Process monitor, refreshed by a worker thread.
    Top(Box<Top>),
    View {
        title: String,
        view: Viewer,
    },
    Edit {
        editor: Editor,
        error: Option<String>,
    },
    /// Load or save running in a worker thread.
    Work(Job),
    /// Copy or move running in a worker thread, which may ask about name conflicts.
    Xfer(Xfer),
    /// Size prompt: `y` viewer, `n` loads into the editor when `can_load`.
    AskViewer {
        path: PathBuf,
        text: String,
        can_load: bool,
    },
    AskSave {
        editor: Editor,
        to_utf8: bool,
        exit: bool,
        step: Step,
    },
    AskExit(Editor),
    /// Saved connections (Ctrl+N) with the selected row.
    Connections(usize),
    /// Connection being added or edited: type, host, user, port, directory.
    ConnEdit(Box<ConnForm>),
    /// Running containers listed for the connection form.
    ConnPick(Box<ConnPick>),
    /// Alias and path of a bookmark being edited (F4 in the bookmarks).
    BookmarkEdit(Box<BookmarkForm>),
    /// Connect running in a worker; may ask for a host key or password.
    Connecting(Connecting),
    /// Asks before deleting tc's files in this config directory.
    ResetConfig(PathBuf),
    /// A newer release exists: its tag and the "check daily" checkbox.
    Update {
        tag: String,
        check: bool,
    },
    /// Settings form (F9 Tools).
    Settings(SettingsForm),
    /// File properties form (Alt+Enter): mode, owner, group.
    Props(Box<PropsForm>),
}

enum Done {
    Listed(usize, tc_core::Result<Archive>),
    Extracted(tc_core::Result<(TempDir, PathBuf)>),
    /// Remote file downloaded for the editor: connection, remote path, temp copy.
    Fetched(
        Arc<dyn Remote>,
        PathBuf,
        tc_core::Result<(TempDir, PathBuf)>,
    ),
    Loaded(tc_core::Result<Editor>),
    Saved(Editor, tc_core::Result<()>),
    /// Files on the host clipboard for Ctrl+V; `None` when the read was cancelled.
    HostFiles(Option<Vec<PathBuf>>),
    /// File properties applied (what was done before an error stays done).
    Props(tc_core::Result<()>),
    /// Pack or unpack finished.
    Packed(tc_core::Result<()>),
}

pub struct App {
    pub panels: [Panel; 2],
    /// Free bytes + 1 per panel (0 = unknown), with the local directory they are measured for (see `free_tick`).
    pub free: [(PathBuf, Arc<AtomicU64>); 2],
    /// Background tabs per side, in cycle order after the visible one in `panels`.
    pub tabs: [VecDeque<Panel>; 2],
    /// Position of the visible tab per side, for the title.
    pub tab: [usize; 2],
    /// Closed local tabs (side, directory), newest last, for Ctrl+Shift+T.
    closed_tabs: Vec<(usize, PathBuf)>,
    /// Last applied filter popup per side, to prefill it while that filter is shown.
    filter_forms: [Option<FilterForm>; 2],
    pub active: usize,
    pub mode: Mode,
    pub quit: bool,
    /// Visible rows of a panel, set by the UI, used for PgUp/PgDn.
    pub page: usize,
    /// Open text prompt of the viewer or editor.
    pub input: Option<Input>,
    /// Shortcut popup over the current mode: typing filters it, Up/Down select, Enter runs, Esc closes.
    pub help: bool,
    pub help_scroll: usize,
    /// Text typed into the help filter (case-insensitive substring of each line).
    pub help_filter: String,
    /// Font scale (Ctrl+= / Ctrl+-), saved in the settings.
    pub zoom: f32,
    /// Selected line of the filtered help text.
    pub help_sel: usize,
    /// Visible text rows of the help popup, set by the UI.
    pub help_rows: usize,
    /// Last search, used by next/previous.
    pub search: Option<Regex>,
    /// Short result of the last key, shown in the viewer or editor, e.g. "not found".
    pub note: String,
    /// Editor clipboard, kept across files (Ctrl+V); the system clipboard is fed through `copied`.
    clipboard: String,
    /// `clipboard` holds whole lines (copied without a selection): Ctrl+V puts them above the cursor line.
    line_clip: bool,
    /// Replacement of a running one-by-one replace.
    replacing: Option<String>,
    /// Search with exact case instead of smart case (Alt+C).
    exact: bool,
    /// Search patterns are regular expressions; off, they match the text literally.
    search_regex: bool,
    /// Search dialog of the viewer / editor (F3, F7, Ctrl+F), open over the text.
    pub search_form: Option<SearchForm>,
    /// Text for the main loop to put on the system clipboard (OSC 52).
    pub copied: Option<String>,
    /// Files copied or cut with Ctrl+C / Ctrl+X, until pasted (a cut is pasted once).
    pub file_clip: Option<FileClip>,
    /// Host clipboard files seen at the last Ctrl+V: a different list is newer than `file_clip`.
    last_host: Vec<PathBuf>,
    /// Find form as last searched or cancelled; Ctrl+F reopens it.
    last_find: Option<FindForm>,
    /// Row of the last Ctrl+Y choice.
    compare_last: usize,
    /// Multi-rename settings of past runs ([`rows_to_line`]), oldest first; Ctrl+M opens with the last.
    rename_history: Vec<String>,
    /// Find files forms of past searches ([`FindForm::to_line`]), oldest first.
    finds: Vec<String>,
    /// Sync options of past runs ([`rows_to_line`]), oldest first; Ctrl+E opens with the last.
    syncs: Vec<String>,
    /// Patterns of the viewer / editor search dialog, oldest first.
    find_history: Vec<String>,
    /// Directory of the settings and history files (none: not persisted).
    config_dir: Option<PathBuf>,
    /// A running sync compares again when it ends.
    sync_again: Option<tools::sync::SyncSetup>,
    /// Find results while a result is open in the viewer or editor; shown again after it.
    found: Option<Found>,
    /// The batch being renamed, and the last one that finished completely (undo, until quit).
    rename_running: Option<RenameBatch>,
    rename_undo: Option<RenameBatch>,
    /// The running transfer pastes a cut: `file_clip` is dropped once it succeeds.
    cut_pending: bool,
    /// Size calculation in a worker thread: directory and its progress (`scanned` = result ready).
    pub dir_job: Option<(usize, PathBuf, Arc<ops::Progress>)>,
    /// Ctrl+L: directories (side, path) still to size after `dir_job`, last first.
    dir_queue: Vec<(usize, PathBuf)>,
    /// Viewer line numbers on (`l`).
    pub view_numbers: bool,
    /// Bookmarked directories and the file they are saved to (none: not persisted).
    pub hotlist: Vec<hotlist::Bookmark>,
    /// `/` filter of the open bookmark or connection list.
    pub list_filter: Filter,
    pub hotlist_file: Option<PathBuf>,
    /// Visited directories (frecency) and the file they are saved to.
    pub popular: Vec<tc_core::popular::Popular>,
    pub popular_file: Option<PathBuf>,
    /// Ctrl+K: navigation of the active panel is repeated in the other.
    pub sync_browse: bool,
    /// Command history (oldest first) and the file it is saved to.
    pub history: Vec<String>,
    pub history_file: Option<PathBuf>,
    /// Command and directory for the main loop to run (`:` command line).
    /// The `url` of a remote connection runs it there over `ssh`.
    pub run: Option<(String, PathBuf, Option<String>)>,
    /// Entry extracted from an archive for the viewer; removed once the viewer is closed.
    view_tmp: Option<TempDir>,
    /// Dir Size left for a viewer or editor; back once the mode is `Normal` again.
    pub ncdu: Option<Ncdu>,
    /// Saved connection URLs (Ctrl+N) and the file they are saved to.
    pub connections: Vec<PathBuf>,
    pub connections_file: Option<PathBuf>,
    /// Remote file open in the editor: saves are uploaded to it; the temp copy lives until the editor closes.
    edit_remote: Option<(Arc<dyn Remote>, PathBuf, TempDir)>,
    /// Last check of the viewed or edited file for outside changes, and the change already asked about.
    watch_at: Instant,
    watch_seen: Option<std::time::SystemTime>,
    /// Daily update check on (settings), the local date it last ran, and the running check.
    update_check: bool,
    update_day: String,
    /// External editor command (Shift+F4), set in the settings.
    editor: PathBuf,
    update_job: Option<thread::JoinHandle<Option<String>>>,
}

/// Largest archive entry F3/F4 extracts to a temp file.
const VIEW_CAP: u64 = 1 << 30;
const READ_ONLY: &str = "Archives are read-only: only F5 copy out and F3/F4 view work here.";
const REMOTE: &str = "Not available on remote panels.";

impl App {
    pub fn new(left: Panel, right: Panel) -> Self {
        Self {
            panels: [left, right],
            free: Default::default(),
            tabs: Default::default(),
            tab: [0; 2],
            closed_tabs: Vec::new(),
            filter_forms: Default::default(),
            active: 0,
            mode: Mode::Normal,
            quit: false,
            page: 10,
            input: None,
            help: false,
            help_scroll: 0,
            help_filter: String::new(),
            zoom: 1.0,
            help_sel: 0,
            help_rows: 0,
            search: None,
            note: String::new(),
            clipboard: String::new(),
            line_clip: false,
            replacing: None,
            exact: false,
            search_regex: true,
            search_form: None,
            copied: None,
            file_clip: None,
            last_host: Vec::new(),
            last_find: None,
            compare_last: 0,
            rename_history: Vec::new(),
            finds: Vec::new(),
            syncs: Vec::new(),
            find_history: Vec::new(),
            config_dir: None,
            sync_again: None,
            found: None,
            rename_running: None,
            rename_undo: None,
            cut_pending: false,
            dir_job: None,
            dir_queue: Vec::new(),
            view_numbers: false,
            hotlist: Vec::new(),
            list_filter: Filter::default(),
            hotlist_file: None,
            popular: Vec::new(),
            popular_file: None,
            sync_browse: false,
            history: Vec::new(),
            history_file: None,
            run: None,
            view_tmp: None,
            ncdu: None,
            connections: Vec::new(),
            connections_file: None,
            edit_remote: None,
            watch_at: Instant::now(),
            watch_seen: None,
            update_check: true,
            update_day: String::new(),
            editor: "code".into(),
            update_job: None,
        }
    }

    pub fn other_dir(&self) -> &Path {
        self.panels[1 - self.active].path()
    }

    /// The screen takes F1 and footer clicks: no prompt, dialog or running scan.
    pub fn idle(&self) -> bool {
        let screen = matches!(self.mode, Mode::Normal | Mode::View { .. })
            || matches!(&self.mode, Mode::Ncdu(st) if !st.scanning() && st.confirm.is_none())
            || matches!(&self.mode, Mode::Top(p) if p.idle())
            || matches!(&self.mode, Mode::Sync(s) if s.idle())
            || matches!(self.mode, Mode::Edit { error: None, .. });
        screen && self.input.is_none()
    }

    /// Longest wait until the next [`App::tick`] without input: short while a worker reports
    /// progress or a result, else the once-a-second disk watch (every frame costs CPU).
    pub fn tick_interval(&self) -> Duration {
        let mut panels = self.panels.iter().chain(self.tabs.iter().flatten());
        let working = match &self.mode {
            Mode::Work(_) | Mode::Xfer(_) | Mode::Connecting(_) => true,
            Mode::ConnPick(p) => p.rows.is_none(),
            Mode::Found(f) if f.running => true,
            Mode::Sync(s) if s.comparing() => true,
            Mode::Ncdu(s) if s.scanning() || s.deleting.is_some() => true,
            Mode::Top(p) if p.kill.is_some() => true,
            // snapshots are seconds apart
            Mode::Top(p) => return p.next_sample(),
            // finished tool screens change on input only and are not watched for disk changes
            Mode::Ncdu(_) | Mode::Found(_) | Mode::Sync(_) => return Duration::from_secs(60),
            _ => false,
        };
        if working || self.dir_job.is_some() || panels.any(|p| p.loading().is_some()) {
            Duration::from_millis(100)
        } else {
            Duration::from_secs(1)
        }
    }

    pub fn on_key(&mut self, key: KeyEvent) {
        self.note.clear();
        // F1 toggles the help window; its own keys arrive through `help_key`
        if key.code == KeyCode::F(1)
            && !key.modifiers.contains(KeyModifiers::ALT)
            && (self.help || self.takes_f1())
        {
            self.help = !self.help;
            self.help_scroll = 0;
            self.help_set_filter(String::new());
            return;
        }
        if self.input.is_some() {
            return self.input_key(key);
        }
        if self.search_form.is_some() {
            return self.search_dialog_key(key);
        }
        match std::mem::replace(&mut self.mode, Mode::Normal) {
            Mode::Normal => self.normal_mode_key(key),
            Mode::Search(text) => self.search_key(text, key),
            Mode::Filter(f) => self.filter_key(f, key),
            Mode::Connections(sel) => self.connections_key(key, sel),
            Mode::ConnEdit(f) => self.conn_form_key(f, key),
            Mode::ConnPick(p) => self.conn_pick_key(p, key),
            Mode::BookmarkEdit(f) => self.bookmark_edit_key(key, *f),
            Mode::Connecting(c) => self.connecting_key(c, key),
            Mode::Confirm(op, targets, text) => self.confirm_key(op, targets, text, key.code),
            Mode::ResetConfig(dir) => self.reset_config_key(key.code, dir),
            Mode::Update { tag, check } => self.update_key(key.code, tag, check),
            Mode::Settings(form) => self.settings_key(key, form),
            Mode::Props(form) => self.props_key(key, form),
            Mode::Transfer(op, targets, mut text) => match key.code {
                KeyCode::Enter if matches!(op, Op::Pack | Op::Unpack) => {
                    self.pack_run(op, targets, &text.text)
                }
                KeyCode::Enter => self.run(op, &targets, &text.text),
                KeyCode::Esc => {}
                _ => {
                    edit_key(&mut text, key);
                    self.mode = Mode::Transfer(op, targets, text);
                }
            },
            Mode::Mkdir(mut name) => match key.code {
                KeyCode::Enter => self.mkdir(&name.text),
                KeyCode::Esc => {}
                _ => {
                    edit_key(&mut name, key);
                    self.mode = Mode::Mkdir(name);
                }
            },
            Mode::Link(ask) => self.link_key(key, ask),
            Mode::NewFile(mut name) => match key.code {
                KeyCode::Enter => self.new_file(&name.text),
                KeyCode::Esc => {}
                _ => {
                    edit_key(&mut name, key);
                    self.mode = Mode::NewFile(name);
                }
            },
            Mode::Cmd(l) => self.cmd_key(l, key),
            Mode::Bookmarks(sel) => self.hotlist_key(key, sel),
            Mode::EntryMenu(sel) => self.entry_menu_key(key.code, sel),
            Mode::Popular(sel) => self.popular_key(key, sel),
            Mode::Compare(sel) => self.compare_key(key.code, sel),
            Mode::Menu(group, sel) => self.menu_key(key.code, group, sel),
            Mode::Drives(rows, sel, panel) => self.drives_key(key.code, rows, sel, panel),
            Mode::DirHistory(rows, sel) => self.dir_history_key(key.code, rows, sel),
            Mode::Found(f) => self.found_key(key, f),
            Mode::FindForm(form) => self.find_form_key(key, form),
            Mode::MultiRename(form) => self.multi_rename_key(key, form),
            Mode::Sync(s) => self.sync_key(key, s),
            Mode::Ncdu(st) => self.ncdu_mode_key(st, key),
            Mode::Top(mut p) => {
                let open = p.key(key, self.page);
                if p.copied.is_some() {
                    self.copied = p.copied.take();
                }
                if open {
                    self.mode = Mode::Top(p);
                }
            }
            Mode::Message(_) => {}
            Mode::Xfer(mut x) => {
                x.key(key);
                self.mode = Mode::Xfer(x);
            }
            Mode::Work(job) => {
                if key.code == KeyCode::Esc {
                    job.cancel.store(true, Ordering::Relaxed);
                }
                self.mode = Mode::Work(job);
            }
            Mode::AskViewer {
                path,
                text,
                can_load,
            } => self.ask_viewer_key(path, text, can_load, key.code),
            Mode::AskExit(editor) => match key.code {
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                    self.next_save_prompt(editor, true, false, Step::Encoding)
                }
                KeyCode::Char('n' | 'N') => self.leave_editor(),
                KeyCode::Esc => {
                    self.mode = Mode::Edit {
                        editor,
                        error: None,
                    }
                }
                _ => self.mode = Mode::AskExit(editor),
            },
            Mode::AskSave {
                editor,
                to_utf8,
                exit,
                step,
            } => match key.code {
                KeyCode::Char('r' | 'R') if step == Step::Changed => self.reload_editor(editor),
                // Enter answers yes, except over another program's changes
                KeyCode::Enter if step != Step::Changed => match step {
                    Step::Encoding => self.next_save_prompt(editor, exit, true, Step::Eol),
                    _ => self.spawn_save(editor, to_utf8, true, exit),
                },
                KeyCode::Char(c @ ('y' | 'Y' | 'n' | 'N')) => {
                    let yes = c.eq_ignore_ascii_case(&'y');
                    match step {
                        Step::Changed if yes => {
                            self.save_prompts(editor, exit, to_utf8, Step::Encoding)
                        }
                        Step::Changed => {
                            self.mode = Mode::Edit {
                                editor,
                                error: None,
                            }
                        }
                        Step::Encoding => self.next_save_prompt(editor, exit, yes, Step::Eol),
                        Step::Eol => self.spawn_save(editor, to_utf8, yes, exit),
                    }
                }
                KeyCode::Esc => {
                    self.mode = Mode::Edit {
                        editor,
                        error: None,
                    }
                }
                _ => {
                    self.mode = Mode::AskSave {
                        editor,
                        to_utf8,
                        exit,
                        step,
                    }
                }
            },
            Mode::Edit { editor, error } => self.editor_key(editor, error, key),
            Mode::View { title, view } => self.viewer_key(title, view, key),
        }
    }

    /// Measure free space in a thread when a panel shows another local directory (a hung mount
    /// must not freeze the UI); a stale thread writes into the replaced counter.
    fn free_tick(&mut self) {
        for (p, f) in self.panels.iter().zip(&mut self.free) {
            let local = p.remote().is_none() && p.archive().is_none() && !p.is_virtual();
            let dir = if local { p.path() } else { Path::new("") };
            if f.0 != dir {
                *f = (dir.to_owned(), Arc::default());
                if local {
                    let (dir, out) = (f.0.clone(), f.1.clone());
                    thread::spawn(move || {
                        if let Some(n) = hotlist::free_space(&dir) {
                            out.store(n.saturating_add(1), Ordering::Relaxed);
                        }
                    });
                }
            }
        }
    }

    fn dir_job_tick(&mut self) {
        if let Some((side, dir, p)) = &self.dir_job
            && p.scanned.load(Ordering::Acquire)
        {
            let (side, dir, bytes) = (*side, dir.clone(), p.total.load(Ordering::Relaxed));
            self.dir_job = None;
            if let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) {
                // only the panel Space was pressed in, the other one may show the same directory
                let panel = &mut self.panels[side];
                if panel.path() == parent && !panel.is_virtual() && panel.archive().is_none() {
                    panel.set_dir_size(name.to_owned(), bytes);
                }
            }
            if let Some((side, next)) = self.dir_queue.pop() {
                self.calc_dir_size(side, next);
            }
        }
    }

    fn cmd_key(&mut self, mut l: LineEdit, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => return,
            KeyCode::Enter => return self.run_cmd(&l.text),
            KeyCode::Up => l.prev(&self.history),
            KeyCode::Down => l.next(&self.history),
            _ => {
                edit_key(&mut l, key);
            }
        }
        self.mode = Mode::Cmd(l);
    }

    /// F9 entries without a shortcut: `Null`, told apart by the modifiers.
    fn keyless_entry(&mut self, mods: KeyModifiers) {
        let alt = mods.contains(KeyModifiers::ALT);
        let shift = mods.contains(KeyModifiers::SHIFT);
        if mods.contains(KeyModifiers::CONTROL) {
            self.link_open(alt);
        } else if shift {
            self.open_repo();
        } else {
            self.open_settings();
        }
    }

    fn normal_mode_key(&mut self, key: KeyEvent) {
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.tc_key(key) {
            return;
        }
        match key.code {
            KeyCode::F(3) if shift => self.new_file_prompt(),
            KeyCode::F(4) if shift => self.external_edit_current(),
            KeyCode::Null if ctrl || alt || shift => self.keyless_entry(key.modifiers),
            KeyCode::F(6) if shift => self.rename(),
            KeyCode::Enter if alt => self.props_open(),
            KeyCode::Enter if self.default_open().is_some() => {
                if let Some(path) = self.default_open() {
                    self.open_default(path);
                }
            }
            KeyCode::F(n @ 1..=2) if alt => {
                self.mode = Mode::Drives(hotlist::mounts(), 0, usize::from(n == 2));
            }
            KeyCode::Char('=') if alt => {
                let path = self.panels[self.active].path().to_owned();
                self.open_in_other(path);
            }
            KeyCode::Char('c' | 'C') if alt && shift => self.copy_paths(),
            KeyCode::Down if alt => self.dir_history_open(),
            KeyCode::Up | KeyCode::Down if shift => {
                // toggle the entry left behind: walking back over a marked range unmarks it
                let delta = if key.code == KeyCode::Up { -1 } else { 1 };
                self.panels[self.active].toggle_and_move(delta);
            }
            KeyCode::PageUp | KeyCode::PageDown if shift => {
                // as many Shift+Up/Down as a page has rows
                let delta = if key.code == KeyCode::PageUp { -1 } else { 1 };
                let panel = &mut self.panels[self.active];
                for _ in 0..self.page.max(1) {
                    let c = panel.cursor();
                    panel.toggle_and_move(delta);
                    if panel.cursor() == c {
                        break; // at the list end: toggled once, not back and forth
                    }
                }
            }
            KeyCode::Home | KeyCode::End if shift => {
                let panel = &mut self.panels[self.active];
                let end = if key.code == KeyCode::Home {
                    0
                } else {
                    usize::MAX
                };
                // marks the range; again on a fully marked range unmarks it
                let c = panel.cursor();
                let on = !panel.range_marked(c, end);
                panel.mark_range(c, end, on);
            }
            KeyCode::Char('.') if alt => self.panels[self.active].select_same_ext(),
            code if key.modifiers.contains(KeyModifiers::CONTROL) => self.ctrl_key(code),
            KeyCode::Left | KeyCode::Right if alt => {
                let delta = if key.code == KeyCode::Left { -1 } else { 1 };
                if let Err(e) = self.panels[self.active].history_step(delta) {
                    self.mode = Mode::error(e.to_string());
                }
            }
            KeyCode::Esc => {
                let panel = &mut self.panels[self.active];
                if panel.cancel_load() {
                    return;
                }
                panel.apply_filter(EntryFilter::default());
                if let Err(e) = panel.leave_virtual() {
                    self.mode = Mode::error(e.to_string());
                }
            }
            // type-to-search: letters and digits start quick search, other keys keep their meaning
            KeyCode::Char(c) if !alt && c.is_alphanumeric() => {
                self.panels[self.active].search(&c.to_string(), 0);
                self.mode = Mode::Search(c.to_string());
            }
            code => self.normal_key(code),
        }
    }

    fn ctrl_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('+' | '=') => self.zoom = zoom_step(self.zoom, 1),
            KeyCode::Char('-') => self.zoom = zoom_step(self.zoom, -1),
            KeyCode::Char('c') => self.clip_files(Op::Copy),
            KeyCode::Char('x') => self.clip_files(Op::Move),
            KeyCode::Char('v') => self.paste(),
            KeyCode::Char('f') => self.find_open(),
            KeyCode::Char('g') => {
                let panel = &mut self.panels[self.active];
                let file = (panel.current())
                    .filter(|_| panel.is_virtual())
                    .map(|e| PathBuf::from(&e.name));
                if let Some(Err(e)) = file.map(|f| panel.reveal(&f)) {
                    self.mode = Mode::error(e.to_string());
                }
            }
            KeyCode::Char('m') => self.multi_rename(),
            KeyCode::Char('o') => self.start_terminal(),
            KeyCode::Char('e') => self.sync_open(),
            KeyCode::Char('n') => self.open_list(Mode::Connections(0)),
            KeyCode::Char('z') => self.popular_open(),
            KeyCode::Char('k') => self.toggle_browse_sync(),
            KeyCode::Char(' ') => self.spawn_ncdu(),
            KeyCode::Char('p') => {
                let r = self.panels[self.active].remote().cloned();
                self.mode = Mode::Top(Box::new(Top::new(r)));
            }
            KeyCode::Char('y') => self.compare_open(),
            KeyCode::Char('a') => self.panels[self.active].select_all(),
            KeyCode::Char('A') => self.panels[self.active].unselect_all(),
            KeyCode::Char('R') => {
                if !self.panels[self.active].restore_selection() {
                    self.mode = Mode::error("No earlier selection in this directory.".into());
                }
            }
            KeyCode::Char('T') => self.reopen_tab(),
            KeyCode::Char('O') => self.tab_to_other_side(),
            KeyCode::Char('u') => {
                self.panels.swap(0, 1);
                self.tabs.swap(0, 1);
                self.tab.swap(0, 1);
                for t in &mut self.closed_tabs {
                    t.0 = 1 - t.0;
                }
                if let Some(job) = &mut self.dir_job {
                    job.0 = 1 - job.0;
                }
            }
            KeyCode::Char('r') => {
                self.free = Default::default();
                if let Err(e) = self.panels[self.active].reload() {
                    self.mode = Mode::error(e.to_string());
                }
            }
            KeyCode::Char('\\') => {
                let panel = &mut self.panels[self.active];
                let root = panel.path().ancestors().last().map(Path::to_owned);
                let result = match root {
                    Some(root) if panel.remote().is_some() => panel.cd(root),
                    Some(root) => panel.go(root),
                    None => Ok(()),
                };
                if let Err(e) = result {
                    self.mode = Mode::error(e.to_string());
                }
            }
            KeyCode::Insert => self.copy_paths(),
            // Ctrl+Left in the right panel, Ctrl+Right in the left: cursor dir / archive into the other panel
            KeyCode::Left | KeyCode::Right if (code == KeyCode::Left) == (self.active == 1) => {
                self.open_cursor_in_other();
            }
            KeyCode::Char('t' | 'w')
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Tab
            | KeyCode::BackTab => self.tab_key(code),
            KeyCode::F(n @ 3..=6) => {
                let key = [SortKey::Name, SortKey::Ext, SortKey::Date, SortKey::Size];
                self.panels[self.active].set_sort(key[usize::from(n) - 3]);
            }
            _ => {}
        }
    }

    /// Quick search: letters, digits and `. _ -` extend the text, Up/Down jump to the
    /// previous/next match.
    /// Esc ends it; any other key ends it too and acts on the cursor file as in normal mode.
    fn search_key(&mut self, mut text: String, key: KeyEvent) {
        let panel = &mut self.panels[self.active];
        match key.code {
            KeyCode::Esc => return,
            KeyCode::Up => {
                panel.search_prev(&text);
            }
            KeyCode::Down => {
                panel.search(&text, 1);
            }
            KeyCode::Backspace => {
                text.pop();
                panel.search(&text, 0);
            }
            KeyCode::Char(c)
                if (c.is_alphanumeric() || "._-".contains(c))
                    && !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                text.push(c);
                panel.search(&text, 0);
            }
            _ => return self.normal_mode_key(key),
        }
        self.mode = Mode::Search(text);
    }

    /// Remember the command and hand it to the main loop; empty does nothing.
    fn run_cmd(&mut self, text: &str) {
        let cmd = text.trim();
        if cmd.is_empty() {
            return;
        }
        if self.ncdu.is_none() && self.panels[self.active].archive().is_some() {
            self.mode = Mode::error("No commands inside an archive.".into());
            return;
        }
        cmdline::push_history(&mut self.history, cmd);
        if let Some(file) = &self.history_file
            && let Err(e) = cmdline::save_history(file, &self.history)
        {
            self.mode = Mode::error(e.to_string());
        }
        let remote = match &self.ncdu {
            Some(st) => st.remote.as_ref(),
            None => self.panels[self.active].remote(),
        };
        self.run = Some((
            cmd.to_owned(),
            self.cmd_dir(),
            remote.map(|r| r.url().to_owned()),
        ));
    }

    /// Where the command line runs: the browsed Dir Size directory, else the active panel.
    pub fn cmd_dir(&self) -> PathBuf {
        self.ncdu
            .as_ref()
            .map_or_else(|| self.panels[self.active].path().to_owned(), Ncdu::path)
    }

    /// After a command ran: files may have changed in both panels.
    pub fn reload_all(&mut self) {
        self.free = Default::default();
        for p in &mut self.panels {
            if let Err(e) = p.reload() {
                self.mode = Mode::error(e.to_string());
            }
        }
    }

    fn normal_key(&mut self, code: KeyCode) {
        let page = self.page as isize;
        let panel = &mut self.panels[self.active];
        // Left goes up like Backspace; Right opens only dirs and archives, never runs a file
        let code = match code {
            KeyCode::Left => KeyCode::Backspace,
            KeyCode::Delete => KeyCode::F(8),
            KeyCode::Right
                if panel
                    .current()
                    .is_some_and(|e| e.is_dir || Format::detect(Path::new(&e.name)).is_some()) =>
            {
                KeyCode::Enter
            }
            c => c,
        };
        match code {
            KeyCode::F(10) => self.quit = true,
            KeyCode::Null => self.ask_reset_config(),
            KeyCode::F(9) => self.mode = Mode::Menu(0, 0),
            KeyCode::Tab => self.active = 1 - self.active,
            KeyCode::Up => panel.move_cursor(-1),
            KeyCode::Down => panel.move_cursor(1),
            KeyCode::PageUp => panel.move_cursor(-page),
            KeyCode::PageDown => panel.move_cursor(page),
            KeyCode::Home => panel.move_cursor(isize::MIN),
            KeyCode::End => panel.move_cursor(isize::MAX),
            KeyCode::Insert => panel.toggle_select(),
            KeyCode::Char(' ') => {
                let dir = panel
                    .current()
                    .filter(|e| e.is_dir && !e.is_parent() && panel.archive().is_none())
                    .filter(|_| panel.remote().is_none())
                    .map(|e| panel.path().join(&e.name));
                panel.toggle_select();
                if let Some(dir) = dir {
                    self.dir_queue.clear();
                    self.calc_dir_size(self.active, dir);
                }
            }
            KeyCode::Char('/') => self.filter_open(),
            KeyCode::Char('+') => self.ask(Ask::Select),
            KeyCode::Char('-') => self.ask(Ask::Deselect),
            KeyCode::Char('*') => panel.invert_selection(),
            KeyCode::Char(':') => self.mode = Mode::Cmd(LineEdit::default()),
            KeyCode::Char('~') => {
                if let Some(home) = std::env::home_dir() {
                    self.go(self.active, home);
                }
            }
            KeyCode::Enter | KeyCode::Backspace => {
                let archive = panel
                    .current()
                    .filter(|e| code == KeyCode::Enter && !e.is_dir && panel.archive().is_none())
                    .filter(|_| panel.remote().is_none())
                    .filter(|e| Format::detect(Path::new(&e.name)).is_some())
                    .map(|e| panel.path().join(&e.name));
                if let Some(file) = archive {
                    return self.spawn_archive(self.active, file);
                }
                let step =
                    browse_sync::step(panel, code == KeyCode::Enter).filter(|_| self.sync_browse);
                let result = if code == KeyCode::Enter {
                    panel.enter().map(drop)
                } else {
                    panel.parent()
                };
                match (result, step) {
                    (Err(e), _) => self.mode = Mode::error(e.to_string()),
                    (Ok(()), Some(step)) => self.browse_follow(step),
                    _ => {}
                }
            }
            KeyCode::F(2) if panel.selection_info().0 > 1 => self.multi_rename(),
            KeyCode::F(2) => self.rename(),
            KeyCode::F(3 | 4) if panel.archive().is_some() => self.view_archive_entry(),
            KeyCode::F(3 | 4) if panel.remote().is_some() => {
                self.fetch_remote(code == KeyCode::F(4))
            }
            KeyCode::F(7) if panel.archive().is_some() => self.mode = Mode::error(READ_ONLY.into()),
            KeyCode::F(3 | 4)
                if self
                    .current_file()
                    .is_some_and(|p| cmdline::opens_externally(&p)) =>
            {
                if let Some(path) = self.current_file() {
                    match code {
                        KeyCode::F(3) => self.open_preview(path),
                        _ => self.open_default(path),
                    }
                }
            }
            KeyCode::F(3 | 4) => {
                if let Some(path) = self.current_file() {
                    let line = self.panels[self.active].hit_line(path.as_os_str());
                    self.open_at(path, line, code == KeyCode::F(4));
                }
            }
            KeyCode::F(5) => self.confirm(Op::Copy),
            KeyCode::F(6) => self.confirm(Op::Move),
            KeyCode::F(8) => self.confirm(Op::Delete),
            KeyCode::F(7) => self.mode = Mode::Mkdir(LineEdit::default()),
            _ => {}
        }
    }

    /// Space on a directory: sum its size in a worker thread (a newer request cancels the older one).
    fn calc_dir_size(&mut self, side: usize, dir: PathBuf) {
        if let Some((_, _, old)) = self.dir_job.take() {
            old.cancel.store(true, Ordering::Relaxed);
        }
        let progress = Arc::new(ops::Progress::default());
        let (p, d) = (progress.clone(), dir.clone());
        thread::spawn(move || ops::scan(&[d], &p));
        self.dir_job = Some((side, dir, progress));
    }

    /// Ctrl+Left in the right panel, Ctrl+Right in the left: open cursor dir or archive
    /// (or containing dir when inside an archive) in the other panel.
    fn open_cursor_in_other(&mut self) {
        let other = 1 - self.active;
        let panel = &self.panels[self.active];
        if let Some(arch) = panel.archive() {
            if let Some(parent) = arch.file.parent() {
                self.go(other, parent.to_owned());
            }
            return;
        }
        if panel.remote().is_none()
            && let Some(entry) = panel.current()
            && !entry.is_dir
            && Format::detect(Path::new(&entry.name)).is_some()
        {
            let file = panel.path().join(&entry.name);
            return self.spawn_archive(other, file);
        }
        let dir = (panel.current())
            .filter(|e| e.is_dir && !e.is_parent() && !panel.is_virtual())
            .map_or_else(|| panel.path().to_owned(), |e| panel.path().join(&e.name));
        self.open_in_other(dir);
    }

    /// Show `path` of the active panel (local or same remote) in the other panel.
    fn open_in_other(&mut self, path: PathBuf) {
        match self.panels[self.active].remote().cloned() {
            Some(r) => {
                if let Err(e) = self.panels[1 - self.active].open_remote(r, path) {
                    self.mode = Mode::error(e.to_string());
                }
            }
            None => self.go(1 - self.active, path),
        }
    }

    fn go(&mut self, i: usize, path: PathBuf) {
        if let Err(e) = self.panels[i].go(path) {
            self.mode = Mode::error(e.to_string());
        }
    }

    fn drives_key(&mut self, code: KeyCode, rows: Vec<PathBuf>, sel: usize, panel: usize) {
        let last = rows.len().saturating_sub(1);
        let mut sel = sel.min(last);
        match code {
            KeyCode::Esc | KeyCode::F(10) | KeyCode::Char('q') => return,
            KeyCode::Up => sel = sel.saturating_sub(1),
            KeyCode::Down => sel = (sel + 1).min(last),
            KeyCode::Enter if !rows.is_empty() => return self.go(panel, rows[sel].clone()),
            _ => {}
        }
        self.mode = Mode::Drives(rows, sel, panel);
    }

    /// Ctrl+Insert: paths of the selection or cursor entry to the system clipboard.
    fn copy_paths(&mut self) {
        let panel = &self.panels[self.active];
        let paths = panel.targets();
        if !paths.is_empty() {
            let url = panel.remote().map_or("", |r| r.url());
            let lines: Vec<_> = paths
                .iter()
                .map(|p| format!("{url}{}", p.to_string_lossy()))
                .collect();
            self.copied = Some(lines.join("\n"));
        }
    }

    /// Regular file under the cursor that Enter hands to the desktop (archives open in the panel).
    fn default_open(&self) -> Option<PathBuf> {
        self.current_file().filter(|p| Format::detect(p).is_none())
    }

    /// Start the default application detached; `xdg-open` and friends return at once.
    fn open_default(&mut self, path: PathBuf) {
        let cwd = path.parent().filter(|d| !d.as_os_str().is_empty());
        self.spawn_detached(&path, cmdline::open_command, cwd);
    }

    /// F3 on media and office files: the host's quick preview.
    fn open_preview(&mut self, path: PathBuf) {
        let cwd = path.parent().filter(|d| !d.as_os_str().is_empty());
        self.spawn_detached(&path, cmdline::view_command, cwd);
    }

    fn spawn_detached(
        &mut self,
        path: &Path,
        command: fn(&Path) -> std::process::Command,
        cwd: Option<&Path>,
    ) {
        use std::process::Stdio;
        let mut c = command(path);
        if let Some(dir) = cwd {
            c.current_dir(dir);
        }
        let spawned = c
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Err(e) = spawned {
            self.mode = Mode::error(format!("{}: {e}", path.display()));
        }
    }

    /// Ctrl+O: system terminal in the active local directory, detached and reaped in the background.
    fn start_terminal(&mut self) {
        use std::process::Stdio;
        let panel = &self.panels[self.active];
        if panel.remote().is_some() || panel.archive().is_some() || panel.is_virtual() {
            self.mode = Mode::error("Terminal: local directories only.".into());
            return;
        }
        let Some(mut cmd) = cmdline::terminal_command(panel.path()) else {
            self.mode = Mode::error("Terminal: no terminal emulator found (set $TERMINAL).".into());
            return;
        };
        match cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
            }
            Err(e) => self.mode = Mode::error(format!("Terminal: {e}")),
        }
    }

    fn ensure_local_writable(&mut self) -> bool {
        let panel = &self.panels[self.active];
        if panel.archive().is_some() {
            self.mode = Mode::error(READ_ONLY.into());
            return false;
        }
        if panel.remote().is_some() {
            self.mode = Mode::error(REMOTE.into());
            return false;
        }
        true
    }

    /// Shift+F3: ask for a new file name (empty prompt).
    fn new_file_prompt(&mut self) {
        if self.ensure_local_writable() {
            self.mode = Mode::NewFile(LineEdit::default());
        }
    }

    /// Create `name` unless it exists (never truncates), then edit it in the internal editor.
    fn new_file(&mut self, name: &str) {
        let dir = self.panels[self.active].path().to_owned();
        let path = dir.join(name);
        if name.is_empty() || path.is_dir() {
            return;
        }
        if std::fs::symlink_metadata(&path).is_err() {
            if let Err(e) = ops::touch(&dir, &OsString::from(name)) {
                self.mode = Mode::error(e.to_string());
                return;
            }
            self.finish(None);
            self.panels[self.active].focus(OsStr::new(name));
        }
        self.edit_path(path);
    }

    /// Shift+F4: edit the cursor file in the external editor.
    fn external_edit_current(&mut self) {
        if self.ensure_local_writable()
            && let Some(path) = self.current_file()
        {
            self.external_edit(path);
        }
    }

    /// Pasted text: into the editor or the open prompt.
    pub fn on_paste(&mut self, text: String) {
        if let Some(input) = &mut self.input {
            return paste_line(&mut input.text, &text);
        }
        if matches!(&self.mode, Mode::Settings(_)) {
            return self.settings_paste(&text);
        }
        match &mut self.mode {
            Mode::Edit {
                editor,
                error: None,
            } => {
                let text = text.replace("\r\n", "\n");
                // still the line tc copied without a selection: above the cursor line, like VS Code
                if self.line_clip && text == self.clipboard {
                    editor.paste_lines(&text);
                } else {
                    editor.insert(&text, false);
                }
            }
            Mode::Cmd(l)
            | Mode::Transfer(_, _, l)
            | Mode::Mkdir(l)
            | Mode::Link(link::LinkAsk { line: l, .. })
            | Mode::NewFile(l) => paste_line(l, &text),
            Mode::ConnEdit(f) => {
                if let Some(FormRow::Text(_, l)) = f.rows.get_mut(f.focus) {
                    paste_line(l, &text);
                }
            }
            Mode::BookmarkEdit(f) => {
                if let Some(l) = f.line_mut() {
                    paste_line(l, &text);
                }
            }
            Mode::Connecting(Connecting {
                ask: Some((Prompt::Password(_), l)),
                ..
            }) => paste_line(l, &text),
            Mode::FindForm(f) => f.paste(&text),
            Mode::MultiRename(f) => f.paste(&text),
            Mode::Xfer(Xfer {
                rename: Some(l), ..
            }) => paste_line(l, &text),
            _ => {
                // lines the app draws itself (list `/` filters, update interval): the empty key
                // runs their side effects (rows rebuild)
                if let Some(l) = self.typed_line() {
                    paste_line(l, &text);
                    self.on_key(KeyEvent::new(KeyCode::Null, KeyModifiers::NONE));
                }
            }
        }
    }

    /// Line typed into outside an egui text field, if one is open.
    fn typed_line(&mut self) -> Option<&mut LineEdit> {
        let f = match &mut self.mode {
            Mode::Top(p) => return p.every_edit.as_mut(),
            Mode::Ncdu(st) => &mut st.filter,
            Mode::Found(f) => &mut f.filter,
            _ => &mut self.list_filter,
        };
        f.editing.then_some(&mut f.line)
    }

    /// True where keys go to the file panel (no prompt, dialog or help open).
    pub fn panel_keys(&self) -> bool {
        matches!(self.mode, Mode::Normal) && self.idle()
    }

    fn current_file(&self) -> Option<PathBuf> {
        let panel = &self.panels[self.active];
        let entry = panel
            .current()
            .filter(|e| !e.is_dir && panel.archive().is_none() && panel.remote().is_none())?;
        Some(panel.path().join(&entry.name))
    }

    /// List an archive in a worker thread; `tick` opens it in `side`.
    fn spawn_archive(&mut self, side: usize, file: PathBuf) {
        let total = std::fs::metadata(&file).map_or(1, |m| m.len());
        let f = file.clone();
        self.spawn("Listing", file, total, false, move |progress, cancel| {
            Done::Listed(side, Archive::open(&f, progress, cancel))
        });
    }

    /// F3/F4 inside an archive: extract the entry to a temp file (worker thread), then view it.
    fn view_archive_entry(&mut self) {
        let panel = &self.panels[self.active];
        let (Some(arch), Some(entry)) = (panel.archive().cloned(), panel.current()) else {
            return;
        };
        let fake = panel.path().join(&entry.name);
        let Some(inner) = arch
            .inner_of(&fake)
            .filter(|_| !entry.is_dir && !entry.is_parent())
        else {
            return;
        };
        if entry.size > VIEW_CAP {
            self.mode = Mode::error("Entry over 1 GiB: copy it out with F5 instead.".into());
            return;
        }
        let total = entry.size;
        self.spawn("Extracting", fake, total, false, move |progress, cancel| {
            Done::Extracted(arch.extract_temp(&inner, VIEW_CAP, progress, cancel))
        });
    }

    /// Run `work` in a thread; `tick` collects the result.
    fn spawn(
        &mut self,
        label: &'static str,
        path: PathBuf,
        total: u64,
        exit: bool,
        work: impl FnOnce(&AtomicU64, &AtomicBool) -> Done + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        let (progress, cancel) = (
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (p, c) = (progress.clone(), cancel.clone());
        thread::spawn(move || {
            let _ = tx.send(work(&p, &c));
        });
        self.mode = Mode::Work(Job {
            label,
            path,
            rx,
            progress,
            cancel,
            total,
            exit,
            started: Instant::now(),
        });
    }

    /// Join a finished Dir Size scan; true when one was handled.
    fn ncdu_job_tick(&mut self) -> bool {
        let Mode::Ncdu(st) = &mut self.mode else {
            return false;
        };
        if !st
            .job
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished)
        {
            return false;
        }
        let Some(job) = st.job.take() else {
            return false;
        };
        match job.join() {
            Ok(root) => st.scanned(root),
            // a failed rescan keeps the old tree
            Err(_) if st.splice.is_some() => {
                st.splice = None;
                if let Mode::Ncdu(st) =
                    mem::replace(&mut self.mode, Mode::error("Dir Size scan failed.".into()))
                {
                    self.ncdu = Some(st);
                }
            }
            Err(_) => self.mode = Mode::error("Dir Size scan failed.".into()),
        }
        true
    }

    /// Collect a finished worker result.
    pub fn tick(&mut self) {
        self.free_tick();
        self.watch_tick();
        // dialogs keep a pending listing waiting so its error cannot replace them
        if matches!(self.mode, Mode::Normal) {
            // hidden tabs too: a disconnect drops the session only once its listing is applied
            let tabs = self.tabs.iter_mut().flatten();
            for p in self.panels.iter_mut().chain(tabs) {
                if let Some(Err(e)) = p.poll() {
                    self.mode = Mode::error(e.to_string());
                }
            }
        }
        if matches!(self.mode, Mode::Normal)
            && let Some(st) = self.ncdu.take()
        {
            self.mode = Mode::Ncdu(st);
        }
        if matches!(self.mode, Mode::Normal)
            && let Some(f) = self.found.take()
        {
            self.mode = Mode::Found(f);
        }
        self.popular_tick();
        self.update_tick();
        if matches!(self.mode, Mode::Normal)
            && let Some(setup) = self.sync_again.take()
        {
            self.sync_spawn(setup);
        }
        if matches!(self.mode, Mode::Sync(_)) {
            return self.sync_tick();
        }
        self.dir_job_tick();
        if self.view_tmp.is_some() && !matches!(self.mode, Mode::View { .. }) {
            self.view_tmp = None;
        }
        // Dir Size comes back right after the editor closes, so it ends the remote edit too
        if self.edit_remote.is_some() && matches!(self.mode, Mode::Normal | Mode::Ncdu(_)) {
            self.edit_remote = None;
        }
        if matches!(self.mode, Mode::Connecting(_)) {
            return self.connect_tick();
        }
        if matches!(self.mode, Mode::ConnPick(_)) {
            return self.conn_pick_tick();
        }
        if let Mode::Found(f) = &mut self.mode {
            f.pump();
            return self.branch_tick();
        }
        if let Mode::Top(p) = &mut self.mode
            && let Some(e) = p.tick()
        {
            self.mode = Mode::error(format!("Processes: {e}"));
            return;
        }
        if self.ncdu_job_tick() {
            return;
        }
        if matches!(self.mode, Mode::Xfer(_)) {
            return self.xfer_tick();
        }
        let Mode::Work(job) = &self.mode else {
            return;
        };
        let done = match job.rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(done) => done,
            Err(TryRecvError::Disconnected) => {
                self.rename_running = None;
                self.mode = Mode::error("worker thread failed".into());
                return;
            }
        };
        let (exit, path) = (job.exit, job.path.clone());
        self.mode = Mode::Normal;
        match done {
            Done::Listed(side, Ok(archive)) => self.panels[side].open_archive(archive),
            Done::Fetched(r, remote, Ok((tmp, file))) => {
                self.edit_remote = Some((r, remote, tmp));
                self.edit_path(file);
            }
            Done::Fetched(_, _, Err(Error::Cancelled)) => {}
            Done::Fetched(_, remote, Err(e)) => {
                self.mode = Mode::error(format!("{}: {e}", remote.display()))
            }
            Done::Extracted(Ok((tmp, file))) => match Viewer::open(&file) {
                Ok(view) => {
                    self.view_tmp = Some(tmp);
                    self.mode = Mode::View {
                        title: path.display().to_string(),
                        view,
                    };
                }
                Err(e) => self.mode = Mode::error(format!("{}: {e}", path.display())),
            },
            Done::Listed(_, Err(Error::Cancelled)) | Done::Extracted(Err(Error::Cancelled)) => {}
            Done::Listed(_, Err(e)) | Done::Extracted(Err(e)) => {
                self.mode = Mode::error(format!("{}: {e}", path.display()))
            }
            Done::Loaded(Ok(editor)) => {
                self.mode = Mode::Edit {
                    editor,
                    error: None,
                }
            }
            Done::Loaded(Err(Error::Binary)) => self.open_viewer(path),
            Done::Loaded(Err(Error::Cancelled)) => {}
            Done::Loaded(Err(e)) => self.mode = Mode::error(e.to_string()),
            Done::HostFiles(Some(host)) => self.paste_with(host),
            Done::HostFiles(None) => {}
            Done::Props(result) | Done::Packed(result) => {
                let error = result.err().filter(|e| !matches!(e, Error::Cancelled));
                self.finish(error.map(|e| e.to_string()));
            }
            Done::Saved(editor, result) => self.saved(editor, result, exit),
        }
    }
}

#[cfg(test)]
mod tests;
