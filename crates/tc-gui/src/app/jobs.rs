//! Worker threads and `tick`, which collects their results.

use super::{App, Done, Job, Mode, VIEW_CAP};
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::Instant;
use tc_core::archive::{AgeIdentities, Archive};
use tc_core::{Error, hotlist, ops};

impl App {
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

    /// Space on a directory: sum its size in a worker thread (a newer request cancels the older one).
    pub(super) fn calc_dir_size(&mut self, side: usize, dir: PathBuf) {
        if let Some((_, _, old)) = self.dir_job.take() {
            old.cancel.store(true, Ordering::Relaxed);
        }
        let progress = Arc::new(ops::Progress::default());
        let (p, d) = (progress.clone(), dir.clone());
        thread::spawn(move || ops::scan(&[d], &p));
        self.dir_job = Some((side, dir, progress));
    }

    /// List an archive in a worker thread; `tick` opens it in `side`.
    pub(super) fn spawn_archive(&mut self, side: usize, file: PathBuf) {
        self.spawn_archive_with(side, file, None);
    }

    pub(super) fn spawn_archive_with(
        &mut self,
        side: usize,
        file: PathBuf,
        ids: Option<Arc<AgeIdentities>>,
    ) {
        self.spawn_archive_keys(side, file, ids, None);
    }

    pub(super) fn spawn_archive_keys(
        &mut self,
        side: usize,
        file: PathBuf,
        ids: Option<Arc<AgeIdentities>>,
        password: Option<Vec<u8>>,
    ) {
        let total = std::fs::metadata(&file).map_or(1, |m| m.len());
        let f = file.clone();
        self.spawn("Listing", file, total, false, move |progress, cancel| {
            Done::Listed(
                side,
                Archive::open_with_keys(&f, ids, password, progress, cancel).map_err(Error::from),
            )
        });
    }

    /// F3/F4 inside an archive: extract the entry to a temp file (worker thread), then view it.
    pub(super) fn view_archive_entry(&mut self) {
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
            self.mode = Mode::Message("Entry over 1 GiB: copy it out with F5 instead.".into());
            return;
        }
        let total = entry.size;
        self.spawn("Extracting", fake, total, false, move |progress, cancel| {
            Done::Extracted(
                arch.extract_temp(&inner, VIEW_CAP, progress, cancel)
                    .map_err(Error::from),
            )
        });
    }

    /// Run `work` in a thread; `tick` collects the result.
    pub(super) fn spawn(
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
                st.pending = None;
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
        self.containers_tick();
        if matches!(self.mode, Mode::Normal)
            && let Some(setup) = self.sync_again.take()
        {
            self.sync_spawn(setup);
        }
        if matches!(self.mode, Mode::Sync(_)) {
            return self.sync_tick();
        }
        self.dir_job_tick();
        if self.view_tmp.is_some() && !matches!(self.mode, Mode::View { .. } | Mode::Db(_)) {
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
        if matches!(self.mode, Mode::Db(_)) {
            return self.db_tick();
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
        let (exit, path, work_cancelled) = (
            job.exit,
            job.path.clone(),
            job.cancel.load(Ordering::Relaxed),
        );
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
            Done::Extracted(Ok((tmp, file))) => {
                // dropped by the next tick unless the viewer or browser opened
                self.view_tmp = Some(tmp);
                self.mode = super::tools::db::view_mode(&file, path.display().to_string());
            }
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
            Done::PackChecked(out) => self.pack_checked(out, work_cancelled),
            Done::AgeKeyChecked(out) => self.age_key_checked(out, work_cancelled),
            Done::PasswordProbed(out) => self.password_probed(out, work_cancelled, &path),
            Done::PasswordChecked(out) => self.password_checked(out, work_cancelled),
            Done::Props(result) | Done::Packed(result) => {
                let error = result.err().filter(|e| !matches!(e, Error::Cancelled));
                self.finish(error.map(|e| e.to_string()));
            }
            Done::Saved(editor, result) => self.saved(editor, result, exit),
        }
    }
}
