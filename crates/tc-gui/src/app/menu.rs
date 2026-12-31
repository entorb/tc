//! F-key footers, F9 menu bar and toolbar: tables and their clicks.

use super::{App, Mode};
use crate::{KeyCode, KeyEvent, KeyModifiers};

/// Footer bar items of one screen: label, key sent when clicked.
pub type Footer = [(&'static str, KeyCode, KeyModifiers)];

/// Bottom button bar chosen by the held modifier keys (`draw/chrome.rs` maps egui modifiers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModBar {
    Normal,
    Shift,
    Alt,
    Ctrl,
    AltShift,
    CtrlShift,
    Other,
}

pub(super) const fn f(label: &'static str, n: u8) -> (&'static str, KeyCode, KeyModifiers) {
    (label, KeyCode::F(n), KeyModifiers::NONE)
}

pub(super) const CLOSE: (&str, KeyCode, KeyModifiers) = f("F10 Close", 10);

pub(super) const HELP: (&str, KeyCode, KeyModifiers) = f("F1 Help", 1);

pub(super) const VIEW_FOOTER: [(&str, KeyCode, KeyModifiers); 8] = [
    HELP,
    f("F4 Edit", 4),
    f("F7 Search", 7),
    ("g Goto", KeyCode::Char('g'), KeyModifiers::NONE),
    ("w Wrap", KeyCode::Char('w'), KeyModifiers::NONE),
    ("l Lines", KeyCode::Char('l'), KeyModifiers::NONE),
    ("h Hex", KeyCode::Char('h'), KeyModifiers::NONE),
    CLOSE,
];

pub(super) const EDIT_FOOTER: [(&str, KeyCode, KeyModifiers); 6] = [
    HELP,
    f("F2 Save", 2),
    f("F3 Search", 3),
    f("F5 Format", 5),
    f("F8 Del line", 8),
    CLOSE,
];

/// SQLite browser.
pub(super) const DB_FOOTER: [(&str, KeyCode, KeyModifiers); 7] = [
    HELP,
    f("F2 SQL", 2),
    f("F3 Schema", 3),
    f("F5 Export", 5),
    f("F6 Sort", 6),
    ("/ Filter", KeyCode::Char('/'), KeyModifiers::NONE),
    CLOSE,
];

pub(super) const FOUND_FOOTER: [(&str, KeyCode, KeyModifiers); 7] = [
    HELP,
    f("F3 View", 3),
    f("F4 Edit", 4),
    ("/ Filter", KeyCode::Char('/'), KeyModifiers::NONE),
    ("Enter Panel", KeyCode::Enter, KeyModifiers::NONE),
    ("Ctrl+G Go to", KeyCode::Char('g'), KeyModifiers::CONTROL),
    CLOSE,
];

/// Sync Dirs: F5 / F6 sync one way.
pub(super) const SYNC_FOOTER: [(&str, KeyCode, KeyModifiers); 5] = [
    HELP,
    f("F2 Reload", 2),
    f("F5 Left -> Right", 5),
    f("F6 Right -> Left", 6),
    CLOSE,
];

/// Find files form: F2-F5 show the tabs, F10 searches, F9 cancels (like multi-rename).
pub(super) const FIND_FORM_FOOTER: [(&str, KeyCode, KeyModifiers); 7] = [
    HELP,
    f("F2 Name", 2),
    f("F3 Content", 3),
    f("F4 Folders", 4),
    f("F5 Size/Date", 5),
    f("F9 Cancel", 9),
    f("F10 Search", 10),
];

pub(super) const FORM_FOOTER: [(&str, KeyCode, KeyModifiers); 3] = [
    HELP,
    ("Enter Start", KeyCode::Enter, KeyModifiers::NONE),
    CLOSE,
];

pub(super) const PACK_FOOTER: [(&str, KeyCode, KeyModifiers); 3] = [HELP, f("F4 Pack", 4), CLOSE];

pub(super) const AGE_OPEN_FOOTER: [(&str, KeyCode, KeyModifiers); 3] =
    [HELP, f("F4 Open", 4), CLOSE];

pub(super) const AGE_UNPACK_FOOTER: [(&str, KeyCode, KeyModifiers); 3] =
    [HELP, f("F4 Unpack", 4), CLOSE];

pub(super) const PASSWORD_OPEN_FOOTER: [(&str, KeyCode, KeyModifiers); 3] =
    [HELP, f("F4 Open", 4), CLOSE];

pub(super) const PASSWORD_UNPACK_FOOTER: [(&str, KeyCode, KeyModifiers); 3] =
    [HELP, f("F4 Unpack", 4), CLOSE];

/// Multi-rename: F2-F6 show the tabs, F10 runs it (and closes), F9 cancels.
pub(super) const RENAME_FOOTER: [(&str, KeyCode, KeyModifiers); 8] = [
    HELP,
    f("F2 Name", 2),
    f("F3 Replace", 3),
    f("F4 Placeholder", 4),
    f("F5 Clean up", 5),
    f("F6 Editor", 6),
    f("F9 Cancel", 9),
    f("F10 Rename", 10),
];

pub(super) const SETTINGS_FOOTER: [(&str, KeyCode, KeyModifiers); 3] = [
    HELP,
    ("F2 Pick editor", KeyCode::F(2), KeyModifiers::NONE),
    CLOSE,
];

/// Footer bar items: label, key sent when clicked.
pub const FOOTER: [(&str, KeyCode, KeyModifiers); 10] = [
    ("F1 Help", KeyCode::F(1), KeyModifiers::NONE),
    ("F2 Rename", KeyCode::F(2), KeyModifiers::NONE),
    ("F3 View", KeyCode::F(3), KeyModifiers::NONE),
    ("F4 Edit", KeyCode::F(4), KeyModifiers::NONE),
    ("F5 Copy", KeyCode::F(5), KeyModifiers::NONE),
    ("F6 Move", KeyCode::F(6), KeyModifiers::NONE),
    ("F7 Mkdir", KeyCode::F(7), KeyModifiers::NONE),
    ("F8 Delete", KeyCode::F(8), KeyModifiers::NONE),
    ("F9 Menu", KeyCode::F(9), KeyModifiers::NONE),
    ("F10 Quit", KeyCode::F(10), KeyModifiers::NONE),
];

// Modifier bars list only explicit modifier-guarded bindings of that mode (plain F(n) handlers
// that ignore modifiers are not bindings). Labels' first token is what `fmt::key_help` looks up.

const PANEL_SHIFT_BAR: [(&str, KeyCode, KeyModifiers); 7] = [
    ("S-F2 Compare", KeyCode::F(2), KeyModifiers::SHIFT),
    ("S-F3 New file", KeyCode::F(3), KeyModifiers::SHIFT),
    ("S-F4 Ext edit", KeyCode::F(4), KeyModifiers::SHIFT),
    ("S-F5 Copy here", KeyCode::F(5), KeyModifiers::SHIFT),
    ("S-F6 Rename", KeyCode::F(6), KeyModifiers::SHIFT),
    ("S-F8 Del perm", KeyCode::F(8), KeyModifiers::SHIFT),
    ("S-F10 Menu", KeyCode::F(10), KeyModifiers::SHIFT),
];

const PANEL_ALT_BAR: [(&str, KeyCode, KeyModifiers); 10] = [
    ("A-F1 Drives left", KeyCode::F(1), KeyModifiers::ALT),
    ("A-F2 Drives right", KeyCode::F(2), KeyModifiers::ALT),
    ("A-F5 Pack", KeyCode::F(5), KeyModifiers::ALT),
    ("A-F6 Unpack", KeyCode::F(6), KeyModifiers::ALT),
    ("A-F7 Find", KeyCode::F(7), KeyModifiers::ALT),
    ("A-F8 Cmd hist", KeyCode::F(8), KeyModifiers::ALT),
    ("Alt+Enter Props", KeyCode::Enter, KeyModifiers::ALT),
    ("Alt+D Edit path", KeyCode::Char('d'), KeyModifiers::ALT),
    ("Alt+Down Dir hist", KeyCode::Down, KeyModifiers::ALT),
    (
        "Alt+= Other panel here",
        KeyCode::Char('='),
        KeyModifiers::ALT,
    ),
];

const PANEL_CTRL_BAR: [(&str, KeyCode, KeyModifiers); 14] = [
    ("C-F3 Sort name", KeyCode::F(3), KeyModifiers::CONTROL),
    ("C-F4 Sort ext", KeyCode::F(4), KeyModifiers::CONTROL),
    ("C-F5 Sort date", KeyCode::F(5), KeyModifiers::CONTROL),
    ("C-F6 Sort size", KeyCode::F(6), KeyModifiers::CONTROL),
    ("C-F10 Clr filter", KeyCode::F(10), KeyModifiers::CONTROL),
    ("C-F12 Filter", KeyCode::F(12), KeyModifiers::CONTROL),
    (
        "Ctrl+D Bookmarks",
        KeyCode::Char('d'),
        KeyModifiers::CONTROL,
    ),
    ("Ctrl+F Find", KeyCode::Char('f'), KeyModifiers::CONTROL),
    ("Ctrl+R Refresh", KeyCode::Char('r'), KeyModifiers::CONTROL),
    ("Ctrl+O Terminal", KeyCode::Char('o'), KeyModifiers::CONTROL),
    ("Ctrl+T New tab", KeyCode::Char('t'), KeyModifiers::CONTROL),
    (
        "Ctrl+W Close tab",
        KeyCode::Char('w'),
        KeyModifiers::CONTROL,
    ),
    ("Ctrl+N Connect", KeyCode::Char('n'), KeyModifiers::CONTROL),
    (
        "Ctrl+P Processes",
        KeyCode::Char('p'),
        KeyModifiers::CONTROL,
    ),
];

const PANEL_ALT_SHIFT_BAR: [(&str, KeyCode, KeyModifiers); 1] = [(
    "AS-F6 Unpack here",
    KeyCode::F(6),
    KeyModifiers::ALT.union(KeyModifiers::SHIFT),
)];

const PANEL_CTRL_SHIFT_BAR: [(&str, KeyCode, KeyModifiers); 1] = [(
    "CS-F5 Symlink",
    KeyCode::F(5),
    KeyModifiers::CONTROL.union(KeyModifiers::SHIFT),
)];

const FOUND_CTRL_BAR: [(&str, KeyCode, KeyModifiers); 4] = [
    ("C-F3 Sort path", KeyCode::F(3), KeyModifiers::CONTROL),
    ("C-F4 Sort name", KeyCode::F(4), KeyModifiers::CONTROL),
    ("C-F5 Sort date", KeyCode::F(5), KeyModifiers::CONTROL),
    ("C-F6 Sort size", KeyCode::F(6), KeyModifiers::CONTROL),
];

const VIEW_SHIFT_BAR: [(&str, KeyCode, KeyModifiers); 1] =
    [("S-F7 Next match", KeyCode::F(7), KeyModifiers::SHIFT)];

const VIEW_ALT_BAR: [(&str, KeyCode, KeyModifiers); 3] = [
    ("Alt+Left Prev file", KeyCode::Left, KeyModifiers::ALT),
    ("Alt+Right Next file", KeyCode::Right, KeyModifiers::ALT),
    ("Alt+C Case", KeyCode::Char('c'), KeyModifiers::ALT),
];

const EDIT_SHIFT_BAR: [(&str, KeyCode, KeyModifiers); 2] = [
    ("S-F3 Prev match", KeyCode::F(3), KeyModifiers::SHIFT),
    ("S-F7 Next match", KeyCode::F(7), KeyModifiers::SHIFT),
];

const EDIT_CTRL_BAR: [(&str, KeyCode, KeyModifiers); 5] = [
    ("Ctrl+S Save", KeyCode::Char('s'), KeyModifiers::CONTROL),
    ("Ctrl+F Find", KeyCode::Char('f'), KeyModifiers::CONTROL),
    ("Ctrl+G Goto", KeyCode::Char('g'), KeyModifiers::CONTROL),
    ("Ctrl+R Replace", KeyCode::Char('r'), KeyModifiers::CONTROL),
    (
        "Ctrl+Enter Open line",
        KeyCode::Enter,
        KeyModifiers::CONTROL,
    ),
];

const EDIT_ALT_BAR: [(&str, KeyCode, KeyModifiers); 4] = [
    ("Alt+C Case", KeyCode::Char('c'), KeyModifiers::ALT),
    ("Alt+R Replace", KeyCode::Char('r'), KeyModifiers::ALT),
    ("Alt+W Wrap", KeyCode::Char('w'), KeyModifiers::ALT),
    ("Alt+L Lines", KeyCode::Char('l'), KeyModifiers::ALT),
];

const NCDU_SHIFT_BAR: [(&str, KeyCode, KeyModifiers); 1] =
    [("S-F4 Ext edit", KeyCode::F(4), KeyModifiers::SHIFT)];

fn panel_bar(bar: ModBar) -> &'static Footer {
    match bar {
        ModBar::Shift => &PANEL_SHIFT_BAR,
        ModBar::Alt => &PANEL_ALT_BAR,
        ModBar::Ctrl => &PANEL_CTRL_BAR,
        ModBar::AltShift => &PANEL_ALT_SHIFT_BAR,
        ModBar::CtrlShift => &PANEL_CTRL_SHIFT_BAR,
        _ => &[],
    }
}

fn found_bar(bar: ModBar) -> &'static Footer {
    match bar {
        ModBar::Ctrl => &FOUND_CTRL_BAR,
        _ => &[],
    }
}

fn view_bar(bar: ModBar) -> &'static Footer {
    match bar {
        ModBar::Shift => &VIEW_SHIFT_BAR,
        ModBar::Alt => &VIEW_ALT_BAR,
        _ => &[],
    }
}

fn edit_bar(bar: ModBar) -> &'static Footer {
    match bar {
        ModBar::Shift => &EDIT_SHIFT_BAR,
        ModBar::Alt => &EDIT_ALT_BAR,
        ModBar::Ctrl => &EDIT_CTRL_BAR,
        _ => &[],
    }
}

fn ncdu_bar(bar: ModBar) -> &'static Footer {
    match bar {
        ModBar::Shift => &NCDU_SHIFT_BAR,
        _ => &[],
    }
}

pub(super) const C: KeyModifiers = KeyModifiers::CONTROL;

pub(super) const A: KeyModifiers = KeyModifiers::ALT;

pub(super) const S: KeyModifiers = KeyModifiers::SHIFT;

pub(super) const N: KeyModifiers = KeyModifiers::NONE;

/// One menu entry: label with its key, key sent when chosen.
pub type MenuItem = (&'static str, KeyCode, KeyModifiers);

/// F9 menu bar like mc, for systems that swallow keys (macOS): group title and its entries.
pub const MENUS: [(&str, &[MenuItem]); 5] = [
    (
        "File",
        &[
            ("View                F3", KeyCode::F(3), N),
            ("New file            Shift+F3", KeyCode::F(3), S),
            ("Edit                F4", KeyCode::F(4), N),
            ("Edit external       Shift+F4", KeyCode::F(4), S),
            ("Copy                F5", KeyCode::F(5), N),
            ("Copy here           Shift+F5", KeyCode::F(5), S),
            ("Move                F6", KeyCode::F(6), N),
            ("Rename              F2", KeyCode::F(2), N),
            ("Multi-rename        Ctrl+M", KeyCode::Char('m'), C),
            ("Make directory      F7", KeyCode::F(7), N),
            ("Delete              F8", KeyCode::F(8), N),
            ("Delete permanently  Shift+F8", KeyCode::F(8), S),
            ("Pack                Alt+F5", KeyCode::F(5), A),
            ("Unpack              Alt+F6", KeyCode::F(6), A),
            (
                "Unpack here         Alt+Shift+F6",
                KeyCode::F(6),
                A.union(S),
            ),
            (
                "Symlink             Ctrl+Shift+F5",
                KeyCode::F(5),
                C.union(S),
            ),
            // no shortcut: `Null` is never typed, only sent by these entries and F1 help
            ("Hard link", KeyCode::Null, C.union(A)),
            ("Properties          Alt+Enter", KeyCode::Enter, A),
            ("Copy paths          Ctrl+Insert", KeyCode::Insert, C),
            (
                "Copy dir path       Ctrl+Shift+C",
                KeyCode::Char('C'),
                C.union(S),
            ),
            ("Copy files          Ctrl+C", KeyCode::Char('c'), C),
            ("Cut files           Ctrl+X", KeyCode::Char('x'), C),
            ("Paste files         Ctrl+V", KeyCode::Char('v'), C),
            ("Quit                F10", KeyCode::F(10), N),
        ],
    ),
    (
        "Go",
        &[
            ("Home directory      ~", KeyCode::Char('~'), N),
            ("Root directory      Ctrl+\\", KeyCode::Char('\\'), C),
            ("Refresh             Ctrl+R", KeyCode::Char('r'), C),
            ("Drives left         Alt+F1", KeyCode::F(1), A),
            ("Drives right        Alt+F2", KeyCode::F(2), A),
            ("History back        Alt+Left", KeyCode::Left, A),
            ("History forward     Alt+Right", KeyCode::Right, A),
            ("Directory history   Alt+Down", KeyCode::Down, A),
            ("Edit path           Alt+D", KeyCode::Char('d'), A),
            ("Bookmarks           Ctrl+D", KeyCode::Char('d'), C),
            ("Branch view         Ctrl+B", KeyCode::Char('b'), C),
            ("Popular dirs        Ctrl+Z", KeyCode::Char('z'), C),
            ("Sync browsing       Ctrl+K", KeyCode::Char('k'), C),
            ("Connections         Ctrl+N", KeyCode::Char('n'), C),
            (
                "Disconnect all      Ctrl+Shift+F",
                KeyCode::Char('F'),
                C.union(S),
            ),
        ],
    ),
    (
        "Select",
        &[
            ("Select by mask      +", KeyCode::Char('+'), N),
            ("Deselect by mask    -", KeyCode::Char('-'), N),
            ("Invert selection    *", KeyCode::Char('*'), N),
            ("Select all          Ctrl+A", KeyCode::Char('a'), C),
            (
                "Unselect all        Ctrl+Shift+A",
                KeyCode::Char('A'),
                C.union(S),
            ),
            ("Same extension      Alt+.", KeyCode::Char('.'), A),
            ("Unselect same ext   Alt+-", KeyCode::Char('-'), A),
            (
                "Restore selection   Ctrl+Shift+R",
                KeyCode::Char('R'),
                C.union(S),
            ),
            ("Compare, select     Ctrl+Y", KeyCode::Char('y'), C),
            ("Size marked dirs    Ctrl+L", KeyCode::Char('l'), C),
        ],
    ),
    (
        "Tools",
        &[
            ("Help                F1", KeyCode::F(1), N),
            ("Project on GitHub", KeyCode::Null, S),
            ("Dir size (ncdu)     Ctrl+Space", KeyCode::Char(' '), C),
            ("Processes (top)     Ctrl+P", KeyCode::Char('p'), C),
            ("Find files          Ctrl+F", KeyCode::Char('f'), C),
            ("Sync Dirs           Ctrl+E", KeyCode::Char('e'), C),
            ("Go to found file    Ctrl+G", KeyCode::Char('g'), C),
            ("Filter              /", KeyCode::Char('/'), N),
            ("Quick filter        Ctrl+S", KeyCode::Char('s'), C),
            ("Clear filter        Ctrl+F10", KeyCode::F(10), C),
            ("Command line        :", KeyCode::Char(':'), N),
            ("Command history     Alt+F8", KeyCode::F(8), A),
            ("Terminal here       Ctrl+O", KeyCode::Char('o'), C),
            // no shortcut: `Null` is never typed, only sent by these entries and F1 help
            ("Settings", KeyCode::Null, A),
            ("Delete config files", KeyCode::Null, N),
        ],
    ),
    (
        "Panel",
        &[
            ("Swap panels         Ctrl+U", KeyCode::Char('u'), C),
            ("Other panel here    Alt+=", KeyCode::Char('='), A),
            ("New tab             Ctrl+T", KeyCode::Char('t'), C),
            ("Close tab           Ctrl+W", KeyCode::Char('w'), C),
            (
                "Close other tabs    Ctrl+Shift+W",
                KeyCode::Char('W'),
                C.union(S),
            ),
            ("Dir in new tab      Ctrl+Up", KeyCode::Up, C),
            ("Dir in other panel  Ctrl+Shift+Up", KeyCode::Up, C.union(S)),
            (
                "Reopen closed tab   Ctrl+Shift+T",
                KeyCode::Char('T'),
                C.union(S),
            ),
            (
                "Tab to other side   Ctrl+Shift+O",
                KeyCode::Char('O'),
                C.union(S),
            ),
        ],
    ),
];

/// Right-click menu of a panel entry: label with its key, key sent when chosen.
pub const ENTRY_MENU: [MenuItem; 13] = [
    ("View            F3", KeyCode::F(3), N),
    ("Edit            F4", KeyCode::F(4), N),
    ("Copy            F5", KeyCode::F(5), N),
    ("Move            F6", KeyCode::F(6), N),
    ("Rename          F2", KeyCode::F(2), N),
    ("Delete          F8", KeyCode::F(8), N),
    ("Copy files      Ctrl+C", KeyCode::Char('c'), C),
    ("Cut files       Ctrl+X", KeyCode::Char('x'), C),
    ("Paste files     Ctrl+V", KeyCode::Char('v'), C),
    ("Copy paths      Ctrl+Insert", KeyCode::Insert, C),
    ("Same extension  Alt+.", KeyCode::Char('.'), A),
    ("Properties      Alt+Enter", KeyCode::Enter, A),
    ("Terminal here   Ctrl+O", KeyCode::Char('o'), C),
];

/// Font scale one 10 % step up or down, kept within 50 %..300 %.
pub fn zoom_step(zoom: f32, dir: i8) -> f32 {
    ((zoom * 10.0).round() + f32::from(dir)).clamp(5.0, 30.0) / 10.0
}

/// Key a main-help line describes (its first column equals a [`MENUS`] key), if any.
pub fn help_action(line: &str) -> Option<(KeyCode, KeyModifiers)> {
    let col = line.split("  ").next()?.trim();
    MENUS
        .iter()
        .flat_map(|g| g.1)
        .find(|m| m.0.rsplit("  ").next().is_some_and(|k| k.trim() == col))
        .map(|m| (m.1, m.2))
}

/// F-key bar of Dir Size (labels and the keys they send).
pub const NCDU_FOOTER: [(&str, KeyCode, KeyModifiers); 9] = [
    ("F1 Help", KeyCode::F(1), KeyModifiers::NONE),
    ("F3 View", KeyCode::F(3), KeyModifiers::NONE),
    ("F4 Edit", KeyCode::F(4), KeyModifiers::NONE),
    ("F5 Rescan", KeyCode::F(5), KeyModifiers::NONE),
    ("F8 Delete", KeyCode::F(8), KeyModifiers::NONE),
    ("/ Filter", KeyCode::Char('/'), KeyModifiers::NONE),
    ("Tab Size/Count", KeyCode::Tab, KeyModifiers::NONE),
    (": Cmd", KeyCode::Char(':'), KeyModifiers::NONE),
    ("F10 Close", KeyCode::F(10), KeyModifiers::NONE),
];

/// F-key bar of the process monitor.
pub const TOP_FOOTER: [(&str, KeyCode, KeyModifiers); 10] = [
    ("F1 Help", KeyCode::F(1), KeyModifiers::NONE),
    ("F2 Cores", KeyCode::F(2), KeyModifiers::NONE),
    ("F3 Mem", KeyCode::F(3), KeyModifiers::NONE),
    ("Tab Sort", KeyCode::Tab, KeyModifiers::NONE),
    ("/ Filter", KeyCode::Char('/'), KeyModifiers::NONE),
    ("s Interval", KeyCode::Char('s'), KeyModifiers::NONE),
    ("i Info", KeyCode::Char('i'), KeyModifiers::NONE),
    ("F5 Sample", KeyCode::F(5), KeyModifiers::NONE),
    ("F8 Kill", KeyCode::F(8), KeyModifiers::NONE),
    ("F10 Close", KeyCode::F(10), KeyModifiers::NONE),
];

/// Toolbar button: icon, tooltip, key sent when clicked.
pub type ToolItem = (&'static str, &'static str, KeyCode, KeyModifiers);

/// Toolbar groups (navigation, tools).
/// Icons must exist in egui's `emoji-icon-font`; the rest stays in the F9 menu.
pub const TOOLBAR: [&[ToolItem]; 2] = [
    &[
        ("⏴", "History back (Alt+Left)", KeyCode::Left, A),
        ("⏵", "History forward (Alt+Right)", KeyCode::Right, A),
        ("⏶", "Parent directory (Backspace)", KeyCode::Backspace, N),
        ("🏠", "Home directory (~)", KeyCode::Char('~'), N),
        ("⟳", "Refresh (Ctrl+R)", KeyCode::Char('r'), C),
        ("🖧", "Connect to server (Ctrl+N)", KeyCode::Char('n'), C),
    ],
    &[
        ("⌨", "Run command (:)", KeyCode::Char(':'), N),
        ("🗠", "Dir size, ncdu (Ctrl+Space)", KeyCode::Char(' '), C),
        ("🖥", "Process monitor (Ctrl+P)", KeyCode::Char('p'), C),
        ("🔍", "Find files (Ctrl+F)", KeyCode::Char('f'), C),
        (
            "⚖",
            "Compare panels, select newer / single / different (Ctrl+Y)",
            KeyCode::Char('y'),
            C,
        ),
        ("⬌", "Sync Dirs (Ctrl+E)", KeyCode::Char('e'), C),
        ("🖊", "Multi-rename (Ctrl+M)", KeyCode::Char('m'), C),
    ],
];

impl App {
    /// Footer labels send keys: on idle screens, and on the find results and forms.
    pub fn footer_active(&self) -> bool {
        self.idle()
            || (self.input.is_none()
                && matches!(
                    self.mode,
                    Mode::Found(_)
                        | Mode::Db(_)
                        | Mode::FindForm(_)
                        | Mode::MultiRename(_)
                        | Mode::Settings(_)
                        | Mode::Props(_)
                        | Mode::Pack(_)
                        | Mode::AgeKey(_)
                        | Mode::Password(_)
                ))
    }

    /// False for a footer button that would do nothing or only refuse (drawn disabled): writes
    /// in an archive panel, view / edit on a directory. Keys still answer with their message.
    pub fn footer_enabled(&self, code: KeyCode, mods: KeyModifiers) -> bool {
        match &self.mode {
            Mode::Ncdu(st) => {
                !matches!(code, KeyCode::F(3 | 4)) || st.selected().is_some_and(|n| !n.is_dir)
            }
            Mode::Normal => self.panel_footer_enabled(code, mods),
            _ => true,
        }
    }

    fn panel_footer_enabled(&self, code: KeyCode, mods: KeyModifiers) -> bool {
        if mods == KeyModifiers::NONE || mods == KeyModifiers::SHIFT {
            return self.base_panel_footer_enabled(code, mods == KeyModifiers::SHIFT);
        }
        let alt_unpack = (mods == KeyModifiers::ALT && matches!(code, KeyCode::F(5 | 6)))
            || (mods == KeyModifiers::ALT.union(KeyModifiers::SHIFT) && code == KeyCode::F(6));
        if alt_unpack {
            let panel = &self.panels[self.active];
            return panel.remote().is_none() && panel.archive().is_none();
        }
        true
    }

    fn base_panel_footer_enabled(&self, code: KeyCode, shift: bool) -> bool {
        let panel = &self.panels[self.active];
        let arch = panel.archive().is_some();
        let other_arch = self.panels[1 - self.active].archive().is_some();
        let file = panel.current().is_some_and(|e| !e.is_dir);
        match (code, shift) {
            (KeyCode::F(3), false) => file,
            (KeyCode::F(4), _) => file && !arch,
            (KeyCode::F(5), false) => !other_arch,
            (KeyCode::F(6), false) => !arch && !other_arch,
            (KeyCode::F(2 | 3 | 5 | 6 | 7 | 8), _) => !arch,
            _ => true,
        }
    }

    /// Screens that own the window (no menu bar, toolbar or panels): results, sync, Dir Size,
    /// processes, multi-rename.
    pub fn sub_screen(&self) -> bool {
        self.ncdu.is_some()
            || matches!(
                self.mode,
                Mode::Found(_)
                    | Mode::Db(_)
                    | Mode::FindForm(_)
                    | Mode::Sync(_)
                    | Mode::Ncdu(_)
                    | Mode::Top(_)
                    | Mode::MultiRename(_)
            )
    }

    /// F-key bar of the current screen.
    pub fn footer_keys(&self) -> &'static Footer {
        match &self.mode {
            Mode::View { .. } => &VIEW_FOOTER,
            Mode::Edit { .. } | Mode::AskSave { .. } | Mode::AskExit(_) => &EDIT_FOOTER,
            Mode::Found(_) => &FOUND_FOOTER,
            Mode::Db(_) => &DB_FOOTER,
            Mode::Sync(_) => &SYNC_FOOTER,
            Mode::FindForm(_) => &FIND_FORM_FOOTER,
            Mode::MultiRename(_) => &RENAME_FOOTER,
            Mode::Props(_) => &FORM_FOOTER,
            Mode::Pack(_) => &PACK_FOOTER,
            Mode::AgeKey(f) if f.is_open() => &AGE_OPEN_FOOTER,
            Mode::AgeKey(_) => &AGE_UNPACK_FOOTER,
            Mode::Password(f) if f.is_open() => &PASSWORD_OPEN_FOOTER,
            Mode::Password(_) => &PASSWORD_UNPACK_FOOTER,
            Mode::Settings(_) => &SETTINGS_FOOTER,
            Mode::Ncdu(_) => &NCDU_FOOTER,
            Mode::Cmd(_) if self.ncdu.is_some() => &NCDU_FOOTER,
            Mode::Top(_) => &TOP_FOOTER,
            _ => &FOOTER,
        }
    }

    /// Bottom bar for `bar`: `Normal` is the F-key bar, other bars only the screen's bound
    /// modifier shortcuts (empty reserved row when none, or when an input/search overlay owns keys).
    pub fn footer_bar(&self, bar: ModBar) -> &'static Footer {
        if bar == ModBar::Normal {
            return self.footer_keys();
        }
        if bar == ModBar::Other || self.input.is_some() || self.search_form.is_some() {
            return &[];
        }
        match &self.mode {
            Mode::Normal => panel_bar(bar),
            Mode::Found(_) => found_bar(bar),
            Mode::View { .. } => view_bar(bar),
            Mode::Edit { .. } => edit_bar(bar),
            Mode::Ncdu(_) => ncdu_bar(bar),
            _ => &[],
        }
    }

    pub(super) fn menu_key(&mut self, code: KeyCode, group: usize, sel: usize) {
        let n = MENUS.len();
        let len = MENUS[group].1.len();
        match code {
            KeyCode::Esc | KeyCode::F(9 | 10) => {}
            KeyCode::Enter => self.menu_run(group, sel),
            KeyCode::Left => self.mode = Mode::Menu((group + n - 1) % n, 0),
            KeyCode::Right => self.mode = Mode::Menu((group + 1) % n, 0),
            KeyCode::Up => self.mode = Mode::Menu(group, (sel + len - 1) % len),
            KeyCode::Down => self.mode = Mode::Menu(group, (sel + 1) % len),
            KeyCode::Home => self.mode = Mode::Menu(group, 0),
            KeyCode::End => self.mode = Mode::Menu(group, len - 1),
            _ => self.mode = Mode::Menu(group, sel),
        }
    }

    pub fn menu_run(&mut self, group: usize, sel: usize) {
        self.mode = Mode::Normal;
        let (_, c, m) = MENUS[group].1[sel];
        self.on_key(KeyEvent::new(c, m));
    }
}

#[cfg(test)]
mod tests {

    use super::super::menu::{FIND_FORM_FOOTER, FOOTER, MENUS, N};

    use super::super::{App, Mode};

    use crate::{KeyCode, KeyEvent, KeyModifiers};

    use tc_core::panel::Panel;

    use super::super::tests::key;

    #[test]
    fn footer_follows_screen_and_f9_cancels_tool_forms() {
        let tmp = tempfile::tempdir().unwrap();
        let p = || Panel::open(tmp.path()).unwrap();
        let mut app = App::new(p(), p());
        assert_eq!(app.footer_keys(), &FOOTER);
        app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
        assert!(matches!(app.mode, Mode::FindForm(_)));
        assert_eq!(app.footer_keys(), &FIND_FORM_FOOTER);
        key(&mut app, KeyCode::F(9));
        assert!(matches!(app.mode, Mode::Normal));
    }

    #[test]
    fn f9_menu_runs_the_chosen_action() {
        let tmp = tempfile::tempdir().unwrap();
        let open = || Panel::open(tmp.path()).unwrap();
        let mut app = App::new(open(), open());
        app.on_key(KeyEvent::new(KeyCode::F(9), KeyModifiers::NONE));
        assert!(matches!(app.mode, Mode::Menu(..)));
        let i = MENUS[0]
            .1
            .iter()
            .position(|m| m.1 == KeyCode::F(7) && m.2 == N)
            .unwrap();
        for _ in 0..i {
            app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(app.mode, Mode::Mkdir(_)));
    }
}
