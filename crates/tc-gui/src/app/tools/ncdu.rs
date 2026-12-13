//! Dir Size: directory size tree, marks, delete, panelize.

use super::top::Draft;
use crate::app::widgets::{form_text, list_step};
use crate::app::{App, FormRow, Mode, REMOTE, delete_question, delete_text};
use crate::fmt;
use crate::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use tc_core::cmdline::{self, LineEdit};
use tc_core::edit::human;
use tc_core::ncdu::treemap::{self, Tile};
use tc_core::ncdu::{self, Node};
use tc_core::ops;
use tc_core::panel::Entry;
use tc_core::vfs::{self, Remote, Side};

type Deletion = (Vec<usize>, Vec<OsString>, Arc<AtomicUsize>);

/// Dir Size: the scanned tree and the directory being browsed.
pub struct Ncdu {
    pub dir: PathBuf,
    pub root: Node,
    /// Child indices from `root` down to the browsed directory.
    pub(in crate::app) path: Vec<usize>,
    /// Row in `view`.
    pub sel: usize,
    /// Indices into the browsed directory's children shown.
    pub(in crate::app) view: Vec<usize>,
    /// What the scan counts (`/`).
    pub scan_filter: ncdu::Filter,
    /// Filter of the running rescan; becomes `scan_filter` once it finishes, a cancel drops it.
    pub(in crate::app) pending: Option<ncdu::Filter>,
    /// Scan filter popup while open.
    pub draft: Option<Draft>,
    /// Show file count (value, share, bar) instead of size.
    pub by_files: bool,
    /// Path of the running rescan to swap into `root`; `None` for the first scan.
    pub(in crate::app) splice: Option<Vec<usize>>,
    /// Running scan; `root` is empty until it finishes.
    pub(in crate::app) job: Option<thread::JoinHandle<Node>>,
    pub progress: Arc<ops::Progress>,
    /// Delete question, shown while set.
    pub confirm: Option<String>,
    /// Treemap tile last clicked: child indices below the browsed directory. Any key drops it.
    pub(in crate::app) pick: Option<Vec<usize>>,
    /// Entry (child indices from `root`) the delete acts on instead of marks / cursor.
    pub(in crate::app) target: Option<Vec<usize>>,
    /// `confirm` asks whether `target` or its directory is meant.
    pub(in crate::app) choosing: bool,
    /// Connection of a remote panel the tree was scanned on.
    pub(in crate::app) remote: Option<Arc<dyn Remote>>,
    /// Running delete: directory (child indices from `root`), names in it, how many are gone.
    pub(in crate::app) deleting: Option<Deletion>,
    /// Marked names of the browsed directory.
    pub(in crate::app) marked: HashSet<OsString>,
    /// Treemap of the browsed directory and the size it was laid out for; cleared by `rebuild`.
    pub(in crate::app) map: Option<((u32, u32), Vec<Tile>)>,
}

impl Ncdu {
    pub fn scanning(&self) -> bool {
        self.job.is_some()
    }

    pub fn current(&self) -> &Node {
        self.path.iter().fold(&self.root, |n, &i| &n.children[i])
    }

    pub(in crate::app) fn current_mut(&mut self) -> &mut Node {
        let mut n = &mut self.root;
        for &i in &self.path {
            n = &mut n.children[i];
        }
        n
    }

    /// Entry under the cursor.
    pub fn selected(&self) -> Option<&Node> {
        self.view
            .get(self.sel)
            .map(|&i| &self.current().children[i])
    }

    /// Shown entries of the browsed directory.
    pub fn shown(&self) -> impl Iterator<Item = &Node> {
        let dir = self.current();
        self.view.iter().map(|&i| &dir.children[i])
    }

    /// Index in the browsed directory's children of the entry under the cursor.
    pub fn selected_index(&self) -> Option<usize> {
        self.view.get(self.sel).copied()
    }

    pub fn is_marked(&self, n: &Node) -> bool {
        self.marked.contains(&n.name)
    }

    /// Children indices a delete acts on: the shown marked entries, else the selected one.
    pub(in crate::app) fn targets(&self) -> Vec<usize> {
        let dir = self.current();
        let marked: Vec<_> = (self.view.iter().copied())
            .filter(|&i| self.marked.contains(&dir.children[i].name))
            .collect();
        if marked.is_empty() {
            self.selected_index().into_iter().collect()
        } else {
            marked
        }
    }

    /// Node at child indices `at` from `root`.
    fn node(&self, at: &[usize]) -> &Node {
        at.iter().fold(&self.root, |n, &i| &n.children[i])
    }

    /// Path on disk of the node at `at`.
    fn node_path(&self, at: &[usize]) -> PathBuf {
        let mut p = self.dir.clone();
        let mut n = &self.root;
        for &i in at {
            n = &n.children[i];
            p.push(&n.name);
        }
        p
    }

    /// Directory and its children a delete acts on: `target`, else [`Ncdu::targets`].
    fn doomed(&self) -> (Vec<usize>, Vec<usize>) {
        match self.target.as_deref().and_then(<[usize]>::split_last) {
            Some((&i, dir)) => (dir.to_vec(), vec![i]),
            None => (self.path.clone(), self.targets()),
        }
    }

    /// Ask to delete the marked / selected entries or `target`.
    pub(in crate::app) fn delete_ask(&mut self) {
        let (at, indices) = self.doomed();
        let dir = self.node(&at);
        let nodes: Vec<_> = indices.iter().map(|&i| &dir.children[i]).collect();
        if nodes.is_empty() {
            return;
        }
        // a treemap target can be deep down: name it by its full path
        let names: Vec<_> = match &self.target {
            Some(t) => vec![self.node_path(t).display().to_string().into()],
            None => (nodes.iter().take(3))
                .map(|n| n.name.to_string_lossy())
                .collect(),
        };
        let size = nodes.iter().map(|n| n.size).sum();
        let question = delete_question(&names, nodes.len(), Some(size));
        let recursive = nodes.iter().any(|n| n.is_dir);
        self.confirm = Some(delete_text(question, recursive, self.remote.is_some()));
    }

    /// Delete the entry of treemap tile `pick`: below the scanned directory ask first
    /// whether the entry or the directory containing it is meant.
    pub fn delete_tile(&mut self, pick: &[usize]) {
        if pick.is_empty() {
            return;
        }
        let at: Vec<usize> = self.path.iter().chain(pick).copied().collect();
        // the scanned directory itself is never offered
        self.choosing = at.len() > 1;
        self.target = Some(at.clone());
        if !self.choosing {
            return self.delete_ask();
        }
        let (n, dir) = (self.node(&at), &at[..at.len() - 1]);
        let (one, two) = if n.is_dir {
            ("Dir", "Parent dir")
        } else {
            ("File", "Containing dir")
        };
        self.confirm = Some(format!(
            "Delete which?\n\n{one}: {} ({})\n{two}: {} ({})\n\n[1] {one}   [2] {two}   [Esc] Cancel",
            self.node_path(&at).display(),
            human(n.size),
            self.node_path(dir).display(),
            human(self.node(dir).size),
        ));
    }

    /// Remember the clicked treemap tile for Del / F8, `None` after a click in the list.
    pub fn set_pick(&mut self, pick: Option<Vec<usize>>) {
        self.pick = pick;
    }

    /// The picked tile while the cursor is still on its table row.
    fn live_pick(&self) -> Option<&Vec<usize>> {
        (self.pick.as_ref()).filter(|p| p.first().copied() == self.selected_index())
    }

    /// Tile of the picked entry, for its frame.
    pub fn picked_tile(&self) -> Option<&Tile> {
        let pick = self.live_pick()?;
        let tiles = self.tiles();
        (0..tiles.len())
            .filter(|&k| usize::from(tiles[k].depth) + 1 == pick.len())
            .find(|&k| self.tile_chain(k) == *pick)
            .map(|k| &tiles[k])
    }

    /// Remove deleted entries of the directory at `at` from the tree.
    pub(in crate::app) fn drop_names(&mut self, at: &[usize], names: &[OsString]) {
        for name in names {
            let found = self.node(at).children.iter().position(|n| &n.name == name);
            let Some(i) = found else { continue };
            // the browsed directory itself can be the one deleted
            let browsed = self.path.starts_with(at) && self.path.get(at.len()) == Some(&i);
            ncdu::remove(&mut self.root, at, i);
            if browsed {
                self.path.truncate(at.len());
                self.marked.clear();
                self.resort();
            }
        }
        if self.path == at {
            self.marked.retain(|m| !names.contains(m));
        }
        self.rebuild();
    }

    /// Recompute the shown entries after a sort or a change of the tree.
    pub(in crate::app) fn rebuild(&mut self) {
        self.view = (0..self.current().children.len()).collect();
        self.sel = self.sel.min(self.view.len().saturating_sub(1));
        self.map = None;
        self.pick = None;
    }

    /// Treemap of the browsed directory for a `w`×`h` area; laid out again only after a change.
    pub fn treemap(&mut self, w: f32, h: f32, depth: u8, min_side: f32, inset: f32) -> &[Tile] {
        let key = (w.to_bits(), h.to_bits());
        if self.map.as_ref().is_none_or(|(k, _)| *k != key) {
            // count mode: dirs only, 2 levels
            let depth = if self.by_files { depth.min(1) } else { depth };
            let tiles =
                treemap::layout(self.current(), w, h, depth, min_side, inset, self.by_files);
            self.map = Some((key, tiles));
        }
        self.tiles()
    }

    /// Tiles of the last `treemap` call.
    pub fn tiles(&self) -> &[Tile] {
        self.map.as_ref().map_or(&[], |(_, t)| t)
    }

    /// Table row of the innermost tile at (`x`, `y`) of the last treemap, `None` outside or
    /// filtered out.
    pub fn map_row(&self, x: f32, y: f32) -> Option<usize> {
        let top = self.tiles()[self.map_hit(x, y)?].top;
        self.view.iter().position(|&i| i == top)
    }

    /// Node of the innermost tile at (`x`, `y`) of the last treemap, with its path below the
    /// browsed directory.
    pub fn map_node(&self, x: f32, y: f32) -> Option<(PathBuf, &Node)> {
        let mut rel = PathBuf::new();
        let n = (self.map_pick(x, y)?.iter()).fold(self.current(), |n, &i| {
            rel.push(&n.children[i].name);
            &n.children[i]
        });
        Some((rel, n))
    }

    /// Child indices below the browsed directory of the innermost tile at (`x`, `y`).
    pub fn map_pick(&self, x: f32, y: f32) -> Option<Vec<usize>> {
        Some(self.tile_chain(self.map_hit(x, y)?))
    }

    fn tile_chain(&self, k: usize) -> Vec<usize> {
        let tiles = self.tiles();
        let mut chain = Vec::new();
        let mut up = Some(k);
        while let Some(k) = up {
            chain.push(tiles[k].child);
            up = tiles[k].parent;
        }
        chain.reverse();
        chain
    }

    /// Index of the innermost tile at (`x`, `y`) of the last treemap.
    fn map_hit(&self, x: f32, y: f32) -> Option<usize> {
        self.tiles()
            .iter()
            .rposition(|t| x >= t.x && x < t.x + t.w && y >= t.y && y < t.y + t.h)
    }

    /// Browsed directory below `dir`, for the title.
    pub fn path(&self) -> PathBuf {
        let mut p = self.dir.clone();
        let mut n = &self.root;
        for &i in &self.path {
            n = &n.children[i];
            p.push(&n.name);
        }
        p
    }

    pub(in crate::app) fn key(&mut self, code: KeyCode, page: usize) {
        let last = self.view.len().saturating_sub(1);
        if let Some(s) = list_step(code, self.sel, self.view.len(), page) {
            self.sel = s;
            return;
        }
        match code {
            KeyCode::Enter | KeyCode::Right if self.selected().is_some_and(|n| n.is_dir) => {
                self.marked.clear();
                if let Some(i) = self.selected_index() {
                    self.path.push(i);
                }
                self.resort();
            }
            KeyCode::Backspace | KeyCode::Left => {
                self.marked.clear();
                if let Some(i) = self.path.pop() {
                    let name = self.current().children[i].name.clone();
                    self.resort();
                    self.sel = self
                        .current()
                        .children
                        .iter()
                        .position(|n| n.name == name)
                        .unwrap_or(0);
                }
            }
            KeyCode::Tab => {
                let name = self.selected().map(|n| n.name.clone());
                self.by_files = !self.by_files;
                self.resort();
                self.select_name(name);
            }
            KeyCode::Insert | KeyCode::Char(' ') => self.toggle_mark(last),
            _ => {}
        }
    }

    /// F5: scan the browsed directory again in a worker and swap it into the tree.
    pub(in crate::app) fn rescan(&mut self) {
        self.progress = Arc::new(ops::Progress::default());
        self.splice = Some(self.path.clone());
        self.job = Some(spawn_scan(
            self.path(),
            self.remote.clone(),
            self.pending
                .clone()
                .unwrap_or_else(|| self.scan_filter.clone()),
            self.progress.clone(),
        ));
        self.marked.clear();
    }

    /// `/`: the scan filter popup, prefilled with the active filter.
    fn draft_open(&mut self) {
        let f = &self.scan_filter;
        self.draft = Some(Draft {
            rows: vec![
                FormRow::Text(F_INCLUDE, f.include.clone().into()),
                FormRow::Text(F_EXCLUDE, f.exclude.clone().into()),
                FormRow::Check(F_GITIGNORE, f.gitignore),
            ],
            focus: 0,
            error: None,
        });
    }

    /// Popup keys: Tab / Up / Down move, Space toggles, Enter applies and rescans from the
    /// top, Esc cancels. `Err`: a hint to show (gitignore on a remote panel).
    fn draft_key(&mut self, key: KeyEvent) -> Result<(), &'static str> {
        let Some(mut d) = self.draft.take() else {
            return Ok(());
        };
        let n = d.rows.len();
        match key.code {
            KeyCode::Esc => return Ok(()),
            KeyCode::Enter => {
                let gitignore = matches!(d.rows.get(2), Some(FormRow::Check(_, true)));
                if gitignore && self.remote.is_some() {
                    self.draft = Some(d);
                    return Err("Skip gitignored is not available on remote panels.");
                }
                self.pending = Some(ncdu::Filter {
                    include: form_text(&d.rows, F_INCLUDE).trim().to_owned(),
                    exclude: form_text(&d.rows, F_EXCLUDE).trim().to_owned(),
                    gitignore,
                });
                // the whole tree is scanned again: browse its root, no stale rows of a subdirectory
                self.path.clear();
                self.resort();
                self.rescan();
                return Ok(());
            }
            KeyCode::Tab | KeyCode::Down => d.focus = (d.focus + 1) % n,
            KeyCode::BackTab | KeyCode::Up => d.focus = (d.focus + n - 1) % n,
            _ => d.rows[d.focus].key(key),
        }
        self.draft = Some(d);
        Ok(())
    }

    /// A finished scan: the first one is the tree, a rescan replaces the browsed directory.
    pub(in crate::app) fn scanned(&mut self, node: Node) {
        if let Some(f) = self.pending.take() {
            self.scan_filter = f;
        }
        let Some(path) = self.splice.take() else {
            self.root = node;
            self.rebuild();
            return;
        };
        // the cursor row indexes the old children, so read its name before they are replaced
        let name = self.selected().map(|n| n.name.clone());
        ncdu::replace(&mut self.root, &path, node);
        self.resort();
        self.select_name(name);
    }

    /// Mark or unmark the selected entry and move down.
    pub(in crate::app) fn toggle_mark(&mut self, last: usize) {
        if let Some(name) = self.selected().map(|n| n.name.clone())
            && !self.marked.remove(&name)
        {
            self.marked.insert(name);
        }
        self.sel = (self.sel + 1).min(last);
    }

    /// Puts the cursor on the shown entry called `name`, if any.
    pub(in crate::app) fn select_name(&mut self, name: Option<OsString>) {
        if let Some(i) = name.and_then(|name| {
            self.view
                .iter()
                .position(|&i| self.current().children[i].name == name)
        }) {
            self.sel = i;
        }
    }

    /// Sorts the browsed directory and puts the cursor on its first shown entry.
    pub(in crate::app) fn resort(&mut self) {
        let order = if self.by_files {
            ncdu::Order::Count
        } else {
            ncdu::Order::Size
        };
        ncdu::sort(&mut self.current_mut().children, order);
        self.sel = 0;
        self.rebuild();
    }
}

/// Scan `dir` (on `remote` if set) in a worker.
pub(in crate::app) fn spawn_scan(
    dir: PathBuf,
    remote: Option<Arc<dyn Remote>>,
    f: ncdu::Filter,
    p: Arc<ops::Progress>,
) -> thread::JoinHandle<Node> {
    thread::spawn(move || match remote {
        Some(r) => ncdu::scan_remote(r.as_ref(), &dir, &f, &p),
        None => ncdu::scan(&dir, &f, &p),
    })
}

// Scan filter popup row labels.
const F_INCLUDE: &str = "Include";
const F_EXCLUDE: &str = "Exclude";
const F_GITIGNORE: &str = "Skip gitignored";

impl App {
    /// Ctrl+Space: Dir Size of the active panel's directory.
    pub(in crate::app) fn spawn_ncdu(&mut self) {
        let panel = &self.panels[self.active];
        if panel.archive().is_some() {
            self.mode = Mode::Message("Dir Size does not work in archives.".into());
            return;
        }
        self.scan_ncdu(panel.path().to_owned(), panel.remote().cloned());
    }

    /// Scan `dir` in a worker and show its Dir Size.
    pub(in crate::app) fn scan_ncdu(&mut self, dir: PathBuf, remote: Option<Arc<dyn Remote>>) {
        let progress = Arc::new(ops::Progress::default());
        let job = spawn_scan(
            dir.clone(),
            remote.clone(),
            ncdu::Filter::default(),
            progress.clone(),
        );
        self.mode = Mode::Ncdu(Ncdu {
            remote,
            deleting: None,
            marked: HashSet::new(),
            dir,
            root: Node::default(),
            path: Vec::new(),
            sel: 0,
            view: Vec::new(),
            scan_filter: ncdu::Filter::default(),
            pending: None,
            draft: None,
            by_files: false,
            splice: None,
            job: Some(job),
            progress,
            confirm: None,
            pick: None,
            target: None,
            choosing: false,
            map: None,
        });
    }

    /// Keys in Dir Size; only Esc/q/F10 (cancel) work while scanning.
    pub(in crate::app) fn ncdu_mode_key(&mut self, mut st: Ncdu, key: KeyEvent) {
        if st.confirm.is_some() {
            return self.ncdu_confirm_key(st, key.code);
        }
        if st.draft.is_some() {
            if let Err(hint) = st.draft_key(key) {
                self.ncdu = Some(st);
                self.mode = Mode::Message(hint.into());
                return;
            }
            self.mode = Mode::Ncdu(st);
            return;
        }
        let pick = st.live_pick().cloned();
        st.pick = None;
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::F(10) => {
                st.progress.cancel.store(true, Ordering::Relaxed);
                // a cancelled rescan keeps the old tree; the first scan closes the screen
                if st.splice.take().is_some() {
                    st.job = None;
                    st.pending = None;
                    self.mode = Mode::Ncdu(st);
                }
                return;
            }
            _ if st.scanning() => {}
            KeyCode::F(3 | 4) => return self.ncdu_open(st, key),
            KeyCode::F(5) => st.rescan(),
            KeyCode::F(8) | KeyCode::Delete | KeyCode::Char('d') => {
                st.target = None;
                // marks win over the clicked tile
                let marked = st.shown().any(|n| st.is_marked(n));
                match pick.filter(|_| !marked) {
                    Some(p) => st.delete_tile(&p),
                    None => st.delete_ask(),
                }
            }
            // Ctrl+Space opened Dir Size, it does not mark
            KeyCode::Char(' ') if key.modifiers.contains(KeyModifiers::CONTROL) => {}
            KeyCode::Char(':') => {
                self.ncdu = Some(st);
                self.mode = Mode::Cmd(LineEdit::default());
                return;
            }
            KeyCode::Char('i') => return self.ncdu_info(st),
            KeyCode::Char('/') => st.draft_open(),
            KeyCode::Char('p') => return self.ncdu_panelize(st),
            code => st.key(code, self.page),
        }
        self.mode = Mode::Ncdu(st);
    }

    /// `i`: message popup for the selected entry, Dir Size comes back when it closes.
    pub(in crate::app) fn ncdu_info(&mut self, st: Ncdu) {
        let Some(n) = st.selected() else {
            self.mode = Mode::Ncdu(st);
            return;
        };
        let path = st.path().join(&n.name);
        // a remote stat would block the UI thread
        let modified = match st.remote {
            Some(_) => None,
            None => fs::symlink_metadata(&path).and_then(|m| m.modified()).ok(),
        };
        let text = fmt::ncdu_info(&path, n, modified);
        self.ncdu = Some(st);
        self.mode = Mode::Message(text);
    }

    /// `p`: the marked entries, else all shown ones, become a virtual panel in the active panel.
    pub(in crate::app) fn ncdu_panelize(&mut self, st: Ncdu) {
        if st.remote.is_some() {
            // the list's re-stat is local only
            self.ncdu = Some(st);
            self.mode = Mode::Message(REMOTE.into());
            return;
        }
        let dir = st.path();
        let marked = st.marked.iter().any(|m| st.shown().any(|n| &n.name == m));
        let entries = (st.shown())
            .filter(|n| !marked || st.is_marked(n))
            .map(|n| Entry {
                name: dir.join(&n.name).into_os_string(),
                is_dir: n.is_dir,
                is_symlink: false,
                size: n.size,
                modified: None,
                link: None,
                ignored: false,
            })
            .collect();
        let panel = &mut self.panels[self.active];
        panel.panelize(entries, HashMap::new());
        // dates come from a re-stat in a worker
        if let Err(e) = panel.reload() {
            self.mode = Mode::error(e.to_string());
        } else {
            self.mode = Mode::Normal;
        }
    }

    /// Answer to the Dir Size delete question: the entry leaves the tree without a rescan.
    pub(in crate::app) fn ncdu_confirm_key(&mut self, mut st: Ncdu, code: KeyCode) {
        if st.choosing {
            match code {
                KeyCode::Char('1') => {}
                KeyCode::Char('2') => {
                    st.target.as_mut().map(Vec::pop);
                }
                KeyCode::Char('n' | 'N') | KeyCode::Esc => st.confirm = None,
                _ => {
                    self.mode = Mode::Ncdu(st);
                    return;
                }
            }
            st.choosing = false;
            if st.confirm.is_some() {
                st.delete_ask();
            }
            self.mode = Mode::Ncdu(st);
            return;
        }
        let to_trash = match code {
            // no trash on remote panels
            KeyCode::Char('y' | 'Y') | KeyCode::Enter if st.remote.is_none() => true,
            KeyCode::Char('p' | 'P') => false,
            KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                st.confirm = None;
                self.mode = Mode::Ncdu(st);
                return;
            }
            _ => {
                self.mode = Mode::Ncdu(st);
                return;
            }
        };
        st.confirm = None;
        let (at, indices) = st.doomed();
        st.target = None;
        let dir = st.node_path(&at);
        let names: Vec<OsString> = (indices.into_iter())
            .map(|i| st.node(&at).children[i].name.clone())
            .collect();
        let count = Arc::new(AtomicUsize::new(0));
        st.deleting = Some((at, names.clone(), count.clone()));
        let side = st.remote.clone().map_or(Side::Local, Side::Remote);
        self.ncdu = Some(st);
        let paths: Vec<PathBuf> = names.iter().map(|n| dir.join(n)).collect();
        self.spawn_xfer("Delete", (side.clone(), side.clone()), move |p, _| {
            vfs::delete_all(&side, &paths, to_trash, p, || {
                count.fetch_add(1, Ordering::Relaxed);
            })
        });
    }

    /// F3 view, F4 edit, Shift+F4 external editor on the selected file of Dir Size.
    pub(in crate::app) fn ncdu_open(&mut self, st: Ncdu, key: KeyEvent) {
        let Some(path) = st
            .selected()
            .filter(|n| !n.is_dir)
            .map(|n| (st.path().join(&n.name), n.size))
        else {
            self.mode = Mode::Ncdu(st);
            return;
        };
        let (path, size) = path;
        if let Some(r) = st.remote.clone() {
            self.ncdu = Some(st);
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                self.mode = Mode::Message(REMOTE.into());
                return;
            }
            return self.fetch(r, path, size, key.code == KeyCode::F(4));
        }
        self.ncdu = Some(st);
        match key.code {
            KeyCode::F(3) if cmdline::opens_externally(&path) => self.open_preview(path),
            KeyCode::F(4)
                if !key.modifiers.contains(KeyModifiers::SHIFT)
                    && cmdline::opens_externally(&path) =>
            {
                self.open_default(path)
            }
            KeyCode::F(3) => self.open_viewer(path),
            _ if key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.external_edit(path);
            }
            _ => self.edit_path(path),
        }
    }
}

#[cfg(test)]
mod tests {

    use crate::app::{App, Mode};

    use crate::{KeyCode, KeyModifiers};

    #[cfg(unix)]
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};

    use crate::app::tests::{key, settle, two_panels, type_keys, type_text, wait, with};

    #[test]
    fn ncdu_deletes_without_rescan_and_runs_cmd_in_dir() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("many")).unwrap();
        std::fs::write(tmp.path().join("many").join("a"), "x").unwrap();
        std::fs::write(tmp.path().join("big"), "x".repeat(100)).unwrap();
        let mut app = two_panels(tmp.path(), tmp.path());
        with(&mut app, KeyCode::Char(' '), KeyModifiers::CONTROL);
        while matches!(&app.mode, Mode::Ncdu(st) if st.scanning()) {
            app.tick();
        }
        key(&mut app, KeyCode::F(8));
        key(&mut app, KeyCode::Char('n'));
        assert!(tmp.path().join("big").exists());
        key(&mut app, KeyCode::F(8));
        key(&mut app, KeyCode::Char('p'));
        wait(&mut app);
        app.tick();
        assert!(!tmp.path().join("big").exists());
        match &app.mode {
            Mode::Ncdu(st) => {
                assert_eq!((st.root.size, st.root.files), (1, 1));
                assert_eq!(st.current().children[0].name, "many");
            }
            _ => panic!("not in ncdu"),
        }
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::Char(':'));
        type_text(&mut app, "ls");
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.run, Some(("ls".into(), tmp.path().join("many"), None)));
        app.tick();
        assert!(matches!(app.mode, Mode::Ncdu(_)));
    }

    fn ncdu_app(dir: &Path) -> App {
        let mut app = two_panels(dir, dir);
        with(&mut app, KeyCode::Char(' '), KeyModifiers::CONTROL);
        while matches!(&app.mode, Mode::Ncdu(st) if st.scanning()) {
            app.tick();
        }
        app
    }

    #[test]
    fn ncdu_treemap_cache_and_hit_test() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a"), "x".repeat(60)).unwrap();
        std::fs::write(tmp.path().join("b"), "x".repeat(30)).unwrap();
        std::fs::create_dir(tmp.path().join("d")).unwrap();
        std::fs::write(tmp.path().join("d").join("x"), "x".repeat(10)).unwrap();
        let mut app = ncdu_app(tmp.path());
        let Mode::Ncdu(st) = &mut app.mode else {
            panic!()
        };
        let n = st.treemap(100.0, 50.0, 1, 0.0, 0.0).len();
        assert_eq!(n, 4); // a, b, d, d/x
        let ptr = st.map.as_ref().map(|(_, t)| t.as_ptr());
        st.treemap(100.0, 50.0, 1, 0.0, 0.0);
        assert_eq!(st.map.as_ref().map(|(_, t)| t.as_ptr()), ptr);
        // every table row is hit somewhere; innermost tile wins
        let (_, tiles) = st.map.as_ref().unwrap();
        let t = tiles.iter().find(|t| t.depth == 0 && t.top == 0).unwrap();
        let row = st.map_row(t.x + t.w / 2.0, t.y + t.h / 2.0).unwrap();
        assert_eq!(st.shown().nth(row).unwrap().name, "a");
        assert_eq!(st.map_row(-1.0, 0.0), None);
        // the innermost tile's own node, with its path
        let x = tiles.iter().find(|t| t.depth == 1).unwrap();
        let (rel, n) = st.map_node(x.x + x.w / 2.0, x.y + x.h / 2.0).unwrap();
        assert_eq!((rel, n.size), (PathBuf::from("d").join("x"), 10));
        assert!(st.map_node(-1.0, 0.0).is_none());
    }

    #[test]
    fn ncdu_scan_filter_popup_rescans_with_masks() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("node_modules")).unwrap();
        std::fs::write(tmp.path().join("node_modules").join("x.log"), "xxxx").unwrap();
        std::fs::write(tmp.path().join("a.log"), "xx").unwrap();
        std::fs::write(tmp.path().join("b.txt"), "x").unwrap();
        let mut app = ncdu_app(tmp.path());
        let size = |app: &App| match &app.mode {
            Mode::Ncdu(st) => st.root.size,
            _ => panic!("not in ncdu"),
        };
        assert_eq!(size(&app), 7);
        key(&mut app, KeyCode::Char('/'));
        type_keys(&mut app, "*.log");
        key(&mut app, KeyCode::Tab);
        type_keys(&mut app, "node_modules");
        // Esc drops the draft, the tree stays
        key(&mut app, KeyCode::Esc);
        assert!(matches!(&app.mode, Mode::Ncdu(st) if st.draft.is_none() && !st.scanning()));
        key(&mut app, KeyCode::Char('/'));
        type_keys(&mut app, "*.log");
        key(&mut app, KeyCode::Down);
        type_keys(&mut app, "node_modules");
        key(&mut app, KeyCode::Enter);
        while matches!(&app.mode, Mode::Ncdu(st) if st.scanning()) {
            app.tick();
        }
        assert_eq!(size(&app), 2);
        let Mode::Ncdu(st) = &app.mode else { panic!() };
        assert_eq!(
            (
                st.scan_filter.include.as_str(),
                st.scan_filter.exclude.as_str()
            ),
            ("*.log", "node_modules")
        );
        assert!(crate::fmt::ncdu_title(st).contains("exclude node_modules"));
        // reopened prefilled; clearing both fields counts everything again
        key(&mut app, KeyCode::Char('/'));
        let Mode::Ncdu(st) = &app.mode else { panic!() };
        assert!(
            matches!(&st.draft.as_ref().unwrap().rows[0], crate::app::FormRow::Text(_, l) if l.text == "*.log")
        );
        for _ in 0..5 {
            key(&mut app, KeyCode::Backspace);
        }
        key(&mut app, KeyCode::Tab);
        for _ in 0.."node_modules".len() {
            key(&mut app, KeyCode::Backspace);
        }
        key(&mut app, KeyCode::Enter);
        while matches!(&app.mode, Mode::Ncdu(st) if st.scanning()) {
            app.tick();
        }
        assert_eq!(size(&app), 7);
    }

    #[test]
    fn ncdu_filter_applies_with_its_scan_and_cancel_keeps_the_old() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("d")).unwrap();
        for n in ["x", "y", "z"] {
            std::fs::write(tmp.path().join("d").join(n), "x").unwrap();
        }
        let mut app = ncdu_app(tmp.path());
        key(&mut app, KeyCode::Enter); // into d
        key(&mut app, KeyCode::End);
        key(&mut app, KeyCode::Char('/'));
        type_keys(&mut app, "x");
        key(&mut app, KeyCode::Enter);
        // back at the root with fresh rows; the title keeps the old filter until the scan ends
        let Mode::Ncdu(st) = &app.mode else { panic!() };
        assert!(st.path.is_empty() && st.sel == 0 && st.view.len() == 1);
        assert!(!st.scan_filter.active() && st.pending.is_some());
        key(&mut app, KeyCode::Esc);
        let Mode::Ncdu(st) = &app.mode else { panic!() };
        assert!(!st.scanning() && !st.scan_filter.active() && st.pending.is_none());
        key(&mut app, KeyCode::Char('/'));
        type_keys(&mut app, "x");
        key(&mut app, KeyCode::Enter);
        while matches!(&app.mode, Mode::Ncdu(st) if st.scanning()) {
            app.tick();
        }
        let Mode::Ncdu(st) = &app.mode else { panic!() };
        assert_eq!((st.scan_filter.include.as_str(), st.root.files), ("x", 1));
    }

    #[test]
    fn ncdu_treemap_follows_enter() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("d")).unwrap();
        std::fs::write(tmp.path().join("d").join("x"), "x").unwrap();
        std::fs::write(tmp.path().join("d").join("y"), "x").unwrap();
        let mut app = ncdu_app(tmp.path());
        let Mode::Ncdu(st) = &mut app.mode else {
            panic!()
        };
        assert_eq!(st.treemap(10.0, 10.0, 0, 0.0, 0.0).len(), 1);
        key(&mut app, KeyCode::Enter);
        let Mode::Ncdu(st) = &mut app.mode else {
            panic!()
        };
        assert!(st.map.is_none());
        assert_eq!(st.treemap(10.0, 10.0, 0, 0.0, 0.0).len(), 2);
    }

    #[test]
    fn ncdu_treemap_tab_counts_dirs_two_levels() {
        let tmp = tempfile::tempdir().unwrap();
        let deep = tmp.path().join("d").join("e").join("f");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("x"), "x").unwrap();
        std::fs::write(tmp.path().join("loose"), "x").unwrap();
        let mut app = ncdu_app(tmp.path());
        let Mode::Ncdu(st) = &mut app.mode else {
            panic!()
        };
        assert_eq!(st.treemap(100.0, 100.0, u8::MAX, 0.0, 0.0).len(), 5);
        key(&mut app, KeyCode::Tab);
        let Mode::Ncdu(st) = &mut app.mode else {
            panic!()
        };
        assert!(st.map.is_none());
        let tiles = st.treemap(100.0, 100.0, u8::MAX, 0.0, 0.0);
        // d and d/e; no loose file, no d/e/f
        assert_eq!(tiles.len(), 2);
        assert!(
            tiles
                .iter()
                .all(|t| t.kind == tc_core::ncdu::treemap::Kind::Dir && t.depth <= 1)
        );
    }

    #[test]
    fn ncdu_feeds_entries_to_panel() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a"), "x".repeat(30)).unwrap();
        std::fs::write(tmp.path().join("b"), "x".repeat(20)).unwrap();
        std::fs::create_dir(tmp.path().join("c")).unwrap();
        let names = |app: &App| -> Vec<PathBuf> {
            let p = &app.panels[app.active];
            assert!(p.is_virtual());
            p.entries().iter().map(|e| PathBuf::from(&e.name)).collect()
        };
        let mut app = ncdu_app(tmp.path());
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Insert); // b
        key(&mut app, KeyCode::Char('p'));
        assert!(matches!(app.mode, Mode::Normal));
        settle(&mut app);
        assert_eq!(names(&app), [tmp.path().join("b")]);
        let mut app = ncdu_app(tmp.path());
        key(&mut app, KeyCode::Char('p'));
        settle(&mut app);
        let mut all = names(&app);
        all.sort();
        assert_eq!(all, ["a", "b", "c"].map(|n| tmp.path().join(n)));
    }

    #[test]
    fn ncdu_marks_and_deletes_all_marked() {
        let tmp = tempfile::tempdir().unwrap();
        for (n, size) in [("a", 30), ("b", 20), ("c", 10)] {
            std::fs::write(tmp.path().join(n), "x".repeat(size)).unwrap();
        }
        #[cfg(target_os = "linux")] // macOS APFS rejects non-UTF-8 names (EILSEQ)
        let odd = {
            use std::os::unix::ffi::OsStrExt;
            let odd = OsStr::from_bytes(b"f\xff");
            std::fs::write(tmp.path().join(odd), "x").unwrap();
            odd
        };
        let mut app = ncdu_app(tmp.path());
        key(&mut app, KeyCode::Char(' ')); // a, moves down
        key(&mut app, KeyCode::Insert); // b
        key(&mut app, KeyCode::Up);
        key(&mut app, KeyCode::Insert); // b unmarked again, moves down
        key(&mut app, KeyCode::Up);
        key(&mut app, KeyCode::Insert); // b marked
        key(&mut app, KeyCode::F(8));
        let Mode::Ncdu(st) = &app.mode else { panic!() };
        assert!(st.confirm.as_ref().is_some_and(|t| t.contains("2 items (")));
        key(&mut app, KeyCode::Char('p'));
        wait(&mut app);
        app.tick();
        assert!(!tmp.path().join("a").exists() && !tmp.path().join("b").exists());
        assert!(tmp.path().join("c").exists());
        let Mode::Ncdu(st) = &app.mode else { panic!() };
        assert_eq!(
            st.root.size,
            if cfg!(target_os = "linux") { 11 } else { 10 }
        );
        assert!(st.marked.is_empty());
        #[cfg(target_os = "linux")]
        {
            assert!(tmp.path().join(odd).exists());
            assert_eq!(st.root.files, 2);
        }
    }

    #[cfg(unix)]
    #[test]
    fn ncdu_batch_error_asks_and_cancel_stops() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a"), "x".repeat(30)).unwrap();
        let ro = tmp.path().join("ro");
        std::fs::create_dir(&ro).unwrap();
        std::fs::write(ro.join("f"), "x".repeat(20)).unwrap();
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
        let restore = || std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755));
        if std::fs::write(ro.join("probe"), "").is_ok() {
            return restore().unwrap(); // root ignores permissions
        }
        let mut app = ncdu_app(tmp.path());
        key(&mut app, KeyCode::Insert); // a
        key(&mut app, KeyCode::Insert); // ro
        key(&mut app, KeyCode::F(8));
        key(&mut app, KeyCode::Char('p'));
        wait(&mut app);
        assert!(matches!(&app.mode, Mode::Xfer(x) if x.error.is_some()));
        key(&mut app, KeyCode::Esc); // cancel
        wait(&mut app);
        app.tick();
        let Mode::Ncdu(st) = &app.mode else { panic!() };
        assert!(!tmp.path().join("a").exists() && ro.join("f").exists());
        let names: Vec<_> = st.root.children.iter().map(|n| n.name.clone()).collect();
        assert_eq!(names, ["ro"]);
        assert!(st.marked.contains(OsStr::new("ro")));
        restore().unwrap();
    }

    #[test]
    fn remote_ncdu_deletes_all_marked() {
        let left = tempfile::tempdir().unwrap();
        let mem = tc_core::vfs::mem::Mem::new();
        for (n, size) in [("/a", 3), ("/b", 2), ("/c", 1)] {
            mem.put(n, &b"x".repeat(size));
        }
        let mut app = two_panels(left.path(), left.path());
        app.active = 1;
        app.panels[1].open_remote(mem.clone(), "/".into()).unwrap();
        settle(&mut app);
        with(&mut app, KeyCode::Char(' '), KeyModifiers::CONTROL);
        while matches!(&app.mode, Mode::Ncdu(st) if st.scanning()) {
            app.tick();
        }
        key(&mut app, KeyCode::Insert);
        key(&mut app, KeyCode::Insert);
        key(&mut app, KeyCode::F(8));
        key(&mut app, KeyCode::Char('p'));
        settle(&mut app);
        app.tick();
        assert!(mem.get("/a").is_none() && mem.get("/b").is_none() && mem.get("/c").is_some());
        assert!(
            matches!(&app.mode, Mode::Ncdu(st) if st.root.size == 1 && st.current().children.len() == 1)
        );
    }

    #[test]
    fn ncdu_info_popup_and_back() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("f"), "abc").unwrap();
        let mut app = two_panels(tmp.path(), tmp.path());
        with(&mut app, KeyCode::Char(' '), KeyModifiers::CONTROL);
        while matches!(&app.mode, Mode::Ncdu(st) if st.scanning()) {
            app.tick();
        }
        key(&mut app, KeyCode::Char('i'));
        let Mode::Message(text) = &app.mode else {
            panic!("no popup")
        };
        assert!(
            text.contains(&*tmp.path().join("f").to_string_lossy())
                && text.contains("Files:       1")
        );
        key(&mut app, KeyCode::Char('x'));
        app.tick();
        assert!(matches!(app.mode, Mode::Ncdu(_)));
    }

    #[test]
    fn ncdu_sorts_toggles_count_and_browses() {
        let tmp = tempfile::tempdir().unwrap();
        let many = tmp.path().join("many");
        std::fs::create_dir(&many).unwrap();
        for n in ["a", "b", "c"] {
            std::fs::write(many.join(n), "x").unwrap();
        }
        std::fs::write(tmp.path().join("big"), "x".repeat(100)).unwrap();
        let mut app = two_panels(tmp.path(), tmp.path());
        with(&mut app, KeyCode::Char(' '), KeyModifiers::CONTROL);
        while matches!(&app.mode, Mode::Ncdu(st) if st.scanning()) {
            app.tick();
        }
        let top = |app: &App| match &app.mode {
            Mode::Ncdu(st) => st.current().children[st.sel].name.clone(),
            _ => panic!("not in ncdu"),
        };
        assert_eq!(top(&app), "big");
        key(&mut app, KeyCode::Tab); // count mode: sorted by file count, cursor stays on its entry
        assert_eq!(top(&app), "big");
        let Mode::Ncdu(st) = &app.mode else { panic!() };
        assert_eq!(st.current().children[0].name, "many");
        key(&mut app, KeyCode::Home);
        assert_eq!(top(&app), "many");
        key(&mut app, KeyCode::Enter);
        assert_eq!(top(&app), "a");
        key(&mut app, KeyCode::Backspace);
        assert_eq!(top(&app), "many");
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::F(3));
        assert!(matches!(app.mode, Mode::View { .. }));
        key(&mut app, KeyCode::Esc);
        app.tick();
        assert_eq!(top(&app), "a"); // back in Dir Size after the viewer
        key(&mut app, KeyCode::F(10));
        assert!(matches!(app.mode, Mode::Normal) && !app.quit);
    }

    #[test]
    fn ncdu_treemap_delete_asks_entry_or_its_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let sub = tmp.path().join("d").join("e");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("x"), "x".repeat(10)).unwrap();
        std::fs::write(sub.join("y"), "x").unwrap();
        std::fs::write(tmp.path().join("d").join("keep"), "x").unwrap();
        let mut app = ncdu_app(tmp.path());
        let st = |app: &mut App, f: &dyn Fn(&mut super::Ncdu)| {
            let Mode::Ncdu(st) = &mut app.mode else {
                panic!("not in ncdu")
            };
            f(st);
        };
        // d/e/x clicked in the treemap: Del asks, 1 = the file
        st(&mut app, &|s| s.set_pick(Some(vec![0, 0, 0])));
        key(&mut app, KeyCode::Delete);
        st(&mut app, &|s| assert!(s.choosing));
        key(&mut app, KeyCode::Char('p')); // not an answer yet
        key(&mut app, KeyCode::Char('1'));
        key(&mut app, KeyCode::Char('p'));
        wait(&mut app);
        app.tick();
        assert!(!sub.join("x").exists() && sub.join("y").exists());
        st(&mut app, &|s| assert_eq!(s.root.size, 2));
        // inside d, right click on e: 2 = the browsed directory d, view goes up
        key(&mut app, KeyCode::Enter);
        st(&mut app, &|s| s.delete_tile(&[0]));
        key(&mut app, KeyCode::Char('2'));
        key(&mut app, KeyCode::Char('p'));
        wait(&mut app);
        app.tick();
        assert!(!tmp.path().join("d").exists() && tmp.path().exists());
        st(&mut app, &|s| {
            assert_eq!((s.path(), s.root.size), (s.dir.clone(), 0));
        });
    }

    /// Dir Size on a remote panel: scan, view, `:` over ssh and permanent delete.
    #[test]
    fn remote_ncdu_gitignore_is_a_hint() {
        let left = tempfile::tempdir().unwrap();
        let mem = tc_core::vfs::mem::Mem::new();
        mem.put("/f", b"xyz");
        let mut app = two_panels(left.path(), left.path());
        app.active = 1;
        app.panels[1].open_remote(mem.clone(), "/".into()).unwrap();
        settle(&mut app);
        with(&mut app, KeyCode::Char(' '), KeyModifiers::CONTROL);
        while matches!(&app.mode, Mode::Ncdu(st) if st.scanning()) {
            app.tick();
        }
        // gitignore is local only: a hint, the popup stays after it
        key(&mut app, KeyCode::Char('/'));
        key(&mut app, KeyCode::Up);
        key(&mut app, KeyCode::Char(' '));
        key(&mut app, KeyCode::Enter);
        assert!(matches!(&app.mode, Mode::Message(t) if t.contains("remote")));
        key(&mut app, KeyCode::Esc);
        app.tick();
        key(&mut app, KeyCode::Esc);
        assert!(
            matches!(&app.mode, Mode::Ncdu(st) if st.draft.is_none() && !st.scan_filter.active())
        );
    }

    #[test]
    fn remote_ncdu_view_cmd_and_delete() {
        let left = tempfile::tempdir().unwrap();
        let mem = tc_core::vfs::mem::Mem::new();
        mem.dir("/d");
        mem.put("/d/f", b"xyz");
        let mut app = two_panels(left.path(), left.path());
        app.active = 1;
        app.panels[1].open_remote(mem.clone(), "/".into()).unwrap();
        settle(&mut app);
        // `:` on the panel runs over ssh in the panel directory
        key(&mut app, KeyCode::Char(':'));
        type_keys(&mut app, "ls");
        key(&mut app, KeyCode::Enter);
        assert_eq!(
            app.run,
            Some(("ls".into(), "/".into(), Some("mem://".into())))
        );
        app.run = None;
        with(&mut app, KeyCode::Char(' '), KeyModifiers::CONTROL);
        while matches!(&app.mode, Mode::Ncdu(st) if st.scanning()) {
            app.tick();
        }
        assert!(matches!(&app.mode, Mode::Ncdu(st) if (st.root.size, st.root.files) == (3, 1)));
        key(&mut app, KeyCode::Enter); // into "d"
        key(&mut app, KeyCode::F(3));
        settle(&mut app);
        assert!(matches!(&app.mode, Mode::View { title, .. } if title.ends_with("/d/f")));
        key(&mut app, KeyCode::Esc);
        app.tick();
        // F4 edits a temp copy and uploads it on save
        key(&mut app, KeyCode::F(4));
        settle(&mut app);
        assert!(matches!(app.mode, Mode::Edit { .. }));
        key(&mut app, KeyCode::Char('x'));
        key(&mut app, KeyCode::Esc);
        key(&mut app, KeyCode::Char('y'));
        key(&mut app, KeyCode::Char('f')); // formatted: final line break
        wait(&mut app);
        app.tick();
        assert_eq!(mem.get("/d/f").unwrap(), b"xxyz\n");
        assert!(matches!(app.mode, Mode::Ncdu(_)) && app.edit_remote.is_none());
        key(&mut app, KeyCode::Char(':'));
        type_keys(&mut app, "ls");
        key(&mut app, KeyCode::Enter);
        assert!(matches!(&app.run, Some((c, _, Some(u))) if c == "ls" && u == "mem://"));
        app.run = None;
        app.tick();
        key(&mut app, KeyCode::F(8));
        assert!(
            matches!(&app.mode, Mode::Ncdu(st) if st.confirm.as_ref().is_some_and(|t| t.contains("No trash")))
        );
        key(&mut app, KeyCode::Char('y')); // no trash: ignored
        key(&mut app, KeyCode::Char('p'));
        settle(&mut app);
        app.tick();
        assert!(mem.get("/d/f").is_none());
        assert!(
            matches!(&app.mode, Mode::Ncdu(st) if st.root.size == 0 && st.current().children.is_empty())
        );
        key(&mut app, KeyCode::Esc);
        app.tick();
    }

    #[test]
    fn ncdu_ctrl_r_rescans_subtree_in_place() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("sub")).unwrap();
        std::fs::write(tmp.path().join("sub/x"), "123").unwrap();
        std::fs::write(tmp.path().join("y"), "12345").unwrap();
        let mut app = ncdu_app(tmp.path());
        key(&mut app, KeyCode::Down); // sub (3 bytes) below y
        key(&mut app, KeyCode::Enter);
        std::fs::write(tmp.path().join("sub/z"), "x".repeat(10)).unwrap();
        // Esc cancels and keeps the old tree
        with(&mut app, KeyCode::F(5), KeyModifiers::NONE);
        key(&mut app, KeyCode::Esc);
        assert!(matches!(&app.mode, Mode::Ncdu(st) if !st.scanning() && st.root.size == 8));
        with(&mut app, KeyCode::F(5), KeyModifiers::NONE);
        while matches!(&app.mode, Mode::Ncdu(st) if st.scanning()) {
            app.tick();
        }
        let Mode::Ncdu(st) = &app.mode else { panic!() };
        assert_eq!((st.current().files, st.current().size), (2, 13));
        assert_eq!((st.root.files, st.root.size), (3, 18));
        key(&mut app, KeyCode::Backspace);
        let Mode::Ncdu(st) = &app.mode else { panic!() };
        assert!(st.current().children.iter().any(|n| n.name == "y"));
    }

    #[test]
    fn ncdu_ctrl_r_after_shrink_keeps_cursor_valid() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a"), "1234567").unwrap();
        std::fs::write(tmp.path().join("b"), "12").unwrap();
        let mut app = ncdu_app(tmp.path());
        key(&mut app, KeyCode::Down); // b, the last row
        std::fs::remove_file(tmp.path().join("a")).unwrap();
        with(&mut app, KeyCode::F(5), KeyModifiers::NONE);
        while matches!(&app.mode, Mode::Ncdu(st) if st.scanning()) {
            app.tick();
        }
        let Mode::Ncdu(st) = &app.mode else { panic!() };
        assert_eq!((st.current().children.len(), st.root.size), (1, 2));
        assert_eq!(st.selected().map(|n| n.name.clone()), Some("b".into()));
    }
}
