//! Process monitor (Ctrl+P): sampling, sort, filter, kill.

use crate::app::widgets::{form_text, list_step};
use crate::app::{FormRow, edit_key};
use crate::{KeyCode, KeyEvent, KeyModifiers};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use tc_core::cmdline::LineEdit;
use tc_core::top::{self, Criteria, History, Proc, ProcSort, Sampler, Snapshot};
use tc_core::vfs::Remote;

const F_TEXT: &str = "Find (id, command, name)";
const F_MEM: &str = "Min MEM (MB)";
const F_CPU: &str = "Min CPU (%)";
const F_RUN: &str = "Min runtime (min)";

/// Ctrl+C or Ctrl+Insert.
fn is_copy(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char('c') | KeyCode::Insert)
}

/// Filter popup rows (`/`), empty = no limit.
fn filter_rows() -> Vec<FormRow> {
    let text = |label| FormRow::Text(label, LineEdit::default());
    vec![text(F_TEXT), text(F_MEM), text(F_CPU), text(F_RUN)]
}

/// Filter popup values as criteria; `Err` names the field that is not a number of 0 or more.
fn criteria_from(rows: &[FormRow]) -> Result<Criteria, String> {
    let num = |label: &str| -> Result<f64, String> {
        let t = form_text(rows, label).trim().replace(',', ".");
        if t.is_empty() {
            return Ok(0.0);
        }
        t.parse::<f64>()
            .ok()
            .filter(|v| *v >= 0.0)
            .ok_or_else(|| format!("{label}: a number, 0 or more"))
    };
    Ok(Criteria {
        text: form_text(rows, F_TEXT).trim().to_lowercase(),
        min_mem: (num(F_MEM)? * 1_048_576.0) as u64,
        min_cpu: num(F_CPU)? as f32,
        min_run: (num(F_RUN)? * 60.0) as u64,
    })
}

/// Filter popup being edited: rows, focused row, error of the last Enter.
pub struct Draft {
    pub rows: Vec<FormRow>,
    pub focus: usize,
    pub error: Option<String>,
}

/// Process monitor (Ctrl+P): latest snapshot, sorted and filtered, refreshed by a worker.
pub struct Top {
    /// Connection of the remote panel it was opened on; `None`: this computer.
    pub remote: Option<Arc<dyn Remote>>,
    pub(in crate::app) sampler: Sampler,
    /// Time between snapshots, CPU % is averaged over it.
    pub every: Duration,
    /// Interval being typed (`s`), in seconds.
    pub every_edit: Option<LineEdit>,
    pub snap: Snapshot,
    /// Arrival of `snap`; `None` while a first or an asked-for snapshot is on its way.
    got: Option<Instant>,
    /// Chart values since the monitor opened.
    pub hist: History,
    /// One chart per core shown (F2, click on the CPU chart).
    pub cores: bool,
    /// Memory per process name, shown in place of the Command column (F3, click on the
    /// memory chart); `None` while hidden. Of the filtered rows, largest first.
    pub mem_groups: Option<Vec<(String, u64)>>,
    /// Indices into `snap.procs` matching the filter, in sort order.
    pub rows: Vec<usize>,
    pub sel: usize,
    pub sort: ProcSort,
    /// Sort largest / Z first.
    pub desc: bool,
    /// Applied filter values (popup rows) and the criteria they give.
    pub filter_rows: Vec<FormRow>,
    pub crit: Criteria,
    /// Filter popup while open (`/`).
    pub draft: Option<Draft>,
    /// Pid of the process shown in the info popup (`i`), while open.
    pub info: Option<u32>,
    /// Kill question for (pid, name), shown while set.
    pub confirm: Option<(u32, String)>,
    pub(in crate::app) kill: Option<thread::JoinHandle<tc_core::Result<()>>>,
    /// Result of the last kill, shown in the footer until the next key.
    pub status: String,
    /// Command line to put on the system clipboard (Ctrl+C), taken by the app.
    pub copied: Option<String>,
}

impl Top {
    pub(in crate::app) fn new(remote: Option<Arc<dyn Remote>>) -> Self {
        Top {
            sampler: top::sample(remote.clone(), top::INTERVAL),
            every: top::INTERVAL,
            every_edit: None,
            remote,
            snap: Snapshot::default(),
            got: None,
            hist: History::default(),
            cores: false,
            mem_groups: None,
            rows: Vec::new(),
            sel: 0,
            sort: ProcSort::Cpu,
            desc: true,
            filter_rows: filter_rows(),
            crit: Criteria::default(),
            draft: None,
            info: None,
            confirm: None,
            kill: None,
            status: String::new(),
            copied: None,
        }
    }

    /// No prompt or question open.
    pub fn idle(&self) -> bool {
        self.draft.is_none()
            && self.every_edit.is_none()
            && self.confirm.is_none()
            && self.info.is_none()
    }

    /// Process under the cursor.
    pub fn current(&self) -> Option<&Proc> {
        self.rows.get(self.sel).map(|&i| &self.snap.procs[i])
    }

    /// Sort by `key` in its natural direction; again on the same key flips it.
    fn sort_by(&mut self, key: ProcSort) {
        self.desc = if self.sort == key {
            !self.desc
        } else {
            key.desc_first()
        };
        self.sort = key;
    }

    /// Re-sort and re-filter; the cursor keeps its row, so the list does not jump under it.
    pub(in crate::app) fn refresh(&mut self) {
        top::sort(&mut self.snap.procs, self.sort, self.desc);
        self.rows = (0..self.snap.procs.len())
            .filter(|&i| self.crit.matches(&self.snap.procs[i]))
            .collect();
        if let Some(g) = &mut self.mem_groups {
            *g = top::mem_by_name(self.rows.iter().map(|&i| &self.snap.procs[i]));
        }
        self.sel = self.sel.min(self.rows.len().saturating_sub(1));
    }

    /// Time until a frame should look for the next snapshot: short while one is expected.
    pub(in crate::app) fn next_sample(&self) -> Duration {
        self.got.map_or(Duration::from_millis(100), |t| {
            let due = self.every.saturating_sub(t.elapsed());
            due.max(Duration::from_millis(250))
        })
    }

    /// Sample now, at the current interval.
    fn resample(&mut self) {
        self.got = None;
        self.sampler.set_interval(self.every);
    }

    /// Takes the newest snapshot and a finished kill; `Some(error)` when sampling failed.
    pub(in crate::app) fn tick(&mut self) -> Option<String> {
        let mut new = None;
        while let Ok(r) = self.sampler.rx.try_recv() {
            match r {
                // every sample is a chart point, the table shows the newest
                Ok(s) => {
                    self.hist.push(&s);
                    new = Some(s);
                }
                Err(e) => return Some(e.to_string()),
            }
        }
        if let Some(s) = new {
            self.snap = s;
            self.got = Some(Instant::now());
            self.refresh();
        }
        if self
            .kill
            .as_ref()
            .is_some_and(thread::JoinHandle::is_finished)
            && let Some(job) = self.kill.take()
        {
            self.status = match job.join() {
                Ok(Ok(())) => "signal sent".into(),
                Ok(Err(e)) => e.to_string(),
                Err(_) => "kill failed".into(),
            };
        }
        None
    }

    /// `false` closes the monitor.
    pub(in crate::app) fn key(&mut self, key: KeyEvent, page: usize) -> bool {
        self.status.clear();
        if self.confirm.is_some() {
            self.confirm_key(key.code);
            return true;
        }
        if let Some(l) = self.every_edit.take() {
            self.every_key(l, key);
            return true;
        }
        if self.draft.is_some() {
            self.draft_key(key);
            self.refresh();
            return true;
        }
        if is_copy(key) {
            self.copy();
            return true;
        }
        if self.info.is_some() {
            // info popup: i / Esc / F10 close it, other keys wait
            if matches!(key.code, KeyCode::Char('i') | KeyCode::Esc | KeyCode::F(10)) {
                self.info = None;
            }
            return true;
        }
        if let Some(s) = list_step(key.code, self.sel, self.rows.len(), page) {
            self.sel = s;
            return true;
        }
        match key.code {
            // sample now: the next snapshot comes right away
            KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.resample();
            }
            KeyCode::F(5) => self.resample(),
            KeyCode::F(2) => self.cores = !self.cores,
            KeyCode::F(3) => {
                self.mem_groups = self.mem_groups.is_none().then(Vec::new);
            }
            KeyCode::Esc if self.crit.active() => {
                self.filter_rows = filter_rows();
                self.crit = Criteria::default();
            }
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::F(10) => return false,
            KeyCode::Tab => {
                let all = ProcSort::ALL;
                let i = all.iter().position(|&s| s == self.sort).unwrap_or(0);
                self.sort = all[(i + 1) % all.len()];
                self.desc = self.sort.desc_first();
            }
            KeyCode::Char('p') => self.sort_by(ProcSort::Pid),
            KeyCode::Char('u') => self.sort_by(ProcSort::User),
            KeyCode::Char('c') => self.sort_by(ProcSort::Cpu),
            KeyCode::Char('m') => self.sort_by(ProcSort::Mem),
            KeyCode::Char('r') => self.sort_by(ProcSort::Run),
            KeyCode::Char('n') => self.sort_by(ProcSort::Name),
            KeyCode::Char('o') => self.sort_by(ProcSort::Cmd),
            KeyCode::Char('/') | KeyCode::Char('f') => {
                self.draft = Some(Draft {
                    rows: self.filter_rows.clone(),
                    focus: 0,
                    error: None,
                });
            }
            KeyCode::Char('i') => self.info = self.current().map(|p| p.pid),
            KeyCode::Char('s') => {
                self.every_edit = Some(LineEdit::from(self.every.as_secs_f64().to_string()));
            }
            KeyCode::F(8) | KeyCode::Char('k') => {
                self.confirm = self.current().map(|p| (p.pid, p.name.clone()));
            }
            _ => {}
        }
        self.refresh();
        true
    }

    /// Ctrl+C: command line (name when unknown) of the info popup's or cursor process.
    fn copy(&mut self) {
        let p = match self.info {
            Some(pid) => self.snap.procs.iter().find(|p| p.pid == pid),
            None => self.current(),
        };
        if let Some(p) = p {
            let text = if p.cmd.is_empty() { &p.name } else { &p.cmd };
            self.copied = Some(text.clone());
            self.status = "command copied".into();
        }
    }

    /// Filter popup: Tab / Up / Down move between fields, Enter applies, Esc cancels.
    fn draft_key(&mut self, key: KeyEvent) {
        let Some(mut d) = self.draft.take() else {
            return;
        };
        let n = d.rows.len();
        match key.code {
            KeyCode::Esc => return,
            KeyCode::Enter => match criteria_from(&d.rows) {
                Ok(c) => {
                    self.crit = c;
                    self.filter_rows = d.rows;
                    return;
                }
                Err(e) => d.error = Some(e),
            },
            KeyCode::Tab | KeyCode::Down => d.focus = (d.focus + 1) % n,
            KeyCode::BackTab | KeyCode::Up => d.focus = (d.focus + n - 1) % n,
            _ => d.rows[d.focus].key(key),
        }
        self.draft = Some(d);
    }

    /// Typing the update interval: Enter sets it (0.5 to 3600 s), Esc keeps the old one.
    pub(in crate::app) fn every_key(&mut self, mut l: LineEdit, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {}
            KeyCode::Enter => match l.text.trim().replace(',', ".").parse::<f64>() {
                Ok(secs) if (0.5..=3600.0).contains(&secs) => {
                    self.every = Duration::from_secs_f64(secs);
                    self.resample();
                }
                _ => self.status = "update interval: 0.5 to 3600 seconds".into(),
            },
            _ => {
                edit_key(&mut l, key);
                self.every_edit = Some(l);
            }
        }
    }

    /// Answer to the kill question: `t` SIGTERM, `k` SIGKILL, sent in a worker (slow links).
    pub(in crate::app) fn confirm_key(&mut self, code: KeyCode) {
        let force = match code {
            KeyCode::Char('t' | 'T') | KeyCode::Enter => false,
            KeyCode::Char('k' | 'K') => true,
            KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                self.confirm = None;
                return;
            }
            _ => return,
        };
        let Some((pid, name)) = self.confirm.take() else {
            return;
        };
        let r = self.remote.clone();
        self.kill = Some(thread::spawn(move || {
            top::kill(r.as_deref(), pid, &name, force)
        }));
        self.status = format!(
            "sending SIG{} to {pid}",
            if force { "KILL" } else { "TERM" }
        );
    }
}

#[cfg(test)]
mod tests {

    use crate::app::menu::TOP_FOOTER;

    use super::Top;

    use crate::app::{App, Mode};
    use crate::fmt;

    use crate::{KeyCode, KeyModifiers};

    use tc_core::top::ProcSort;

    use crate::app::tests::{key, settle, two_panels, type_keys, with};

    fn top(app: &App) -> &Top {
        match &app.mode {
            Mode::Top(p) => p,
            _ => panic!("not in the process monitor"),
        }
    }

    /// Tick until the next snapshot arrives.
    fn top_wait(app: &mut App) {
        let before = top(app).snap.clone();
        let t = std::time::Instant::now();
        while top(app).snap == before && t.elapsed() < std::time::Duration::from_secs(5) {
            app.tick();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Ctrl+P: snapshot arrives, sort toggles, filter narrows and clears, Esc closes.
    #[test]
    fn process_monitor_sort_filter_close() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = two_panels(dir.path(), dir.path());
        with(&mut app, KeyCode::Char('p'), KeyModifiers::CONTROL);
        while top(&app).rows.is_empty() {
            app.tick();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let all = top(&app).rows.len();
        assert!(app.idle());
        assert_eq!(app.footer_keys(), &TOP_FOOTER);
        key(&mut app, KeyCode::Tab);
        let p = top(&app);
        assert_eq!(p.sort, ProcSort::Mem);
        let mems: Vec<u64> = p.rows.iter().map(|&i| p.snap.procs[i].mem).collect();
        assert!(mems.is_sorted_by(|a, b| a >= b));
        key(&mut app, KeyCode::Tab);
        assert_eq!(top(&app).sort, ProcSort::Run);
        key(&mut app, KeyCode::Tab);
        assert_eq!(top(&app).sort, ProcSort::Name);
        for _ in 0..4 {
            key(&mut app, KeyCode::Tab);
        }
        assert_eq!((top(&app).sort, top(&app).desc), (ProcSort::Cpu, true));
        key(&mut app, KeyCode::Char('o'));
        assert_eq!((top(&app).sort, top(&app).desc), (ProcSort::Cmd, false));
        key(&mut app, KeyCode::Char('o'));
        assert_eq!((top(&app).sort, top(&app).desc), (ProcSort::Cmd, true));
        key(&mut app, KeyCode::Char('c'));
        assert_eq!((top(&app).sort, top(&app).desc), (ProcSort::Cpu, true));
        key(&mut app, KeyCode::Char('c'));
        assert_eq!((top(&app).sort, top(&app).desc), (ProcSort::Cpu, false));
        key(&mut app, KeyCode::Char('c'));
        key(&mut app, KeyCode::F(3));
        let g = top(&app).mem_groups.as_ref().unwrap();
        assert!(!g.is_empty() && g.is_sorted_by(|a, b| a.1 >= b.1));
        key(&mut app, KeyCode::F(3));
        assert!(top(&app).mem_groups.is_none());
        key(&mut app, KeyCode::Char('/'));
        type_keys(&mut app, &std::process::id().to_string());
        let p = top(&app);
        assert!(p.draft.is_some() && p.rows.len() == all);
        key(&mut app, KeyCode::Enter);
        let p = top(&app);
        assert!(p.draft.is_none() && p.rows.len() < all);
        assert_eq!(p.current().map(|c| c.pid), Some(std::process::id()));
        key(&mut app, KeyCode::Esc);
        assert_eq!(top(&app).rows.len(), all);
        // the cursor keeps its row across refreshes
        key(&mut app, KeyCode::Down);
        // a new interval wakes the worker at once, no 2 s wait for the next snapshot
        top(&app)
            .sampler
            .set_interval(std::time::Duration::from_millis(50));
        top_wait(&mut app);
        assert_eq!(top(&app).sel, 1);
        key(&mut app, KeyCode::Char('s'));
        assert_eq!(top(&app).every_edit.as_ref().unwrap().text, "2");
        with(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL);
        type_keys(&mut app, "0,5");
        key(&mut app, KeyCode::Enter);
        assert_eq!(top(&app).every, std::time::Duration::from_millis(500));
        // pasted text lands in the interval line
        key(&mut app, KeyCode::Char('s'));
        with(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL);
        app.on_paste("3".into());
        key(&mut app, KeyCode::Enter);
        assert_eq!(top(&app).every, std::time::Duration::from_secs(3));
        key(&mut app, KeyCode::Char('s'));
        with(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL);
        type_keys(&mut app, "0");
        key(&mut app, KeyCode::Enter);
        let p = top(&app);
        assert_eq!(p.every, std::time::Duration::from_secs(3));
        assert!(p.status.contains("0.5 to 3600"));
        key(&mut app, KeyCode::F(8));
        assert!(top(&app).confirm.is_some());
        key(&mut app, KeyCode::Char('n'));
        assert!(top(&app).confirm.is_none());
        key(&mut app, KeyCode::Esc);
        assert!(matches!(app.mode, Mode::Normal));
    }

    /// Every snapshot is a chart point, one value per core; F2 shows and hides the core charts.
    #[test]
    fn charts_follow_snapshots_and_f2_toggles_cores() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = two_panels(dir.path(), dir.path());
        with(&mut app, KeyCode::Char('p'), KeyModifiers::CONTROL);
        top(&app)
            .sampler
            .set_interval(std::time::Duration::from_millis(50));
        while top(&app).hist.len() < 2 {
            app.tick();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let p = top(&app);
        let last = p.hist.points().last().unwrap();
        assert_eq!(last.cores.len(), p.snap.cores);
        assert!(last.cpu.is_some() && last.net.is_some());
        let charts = fmt::top_charts(p);
        assert!(charts[0].title.starts_with("CPU ") && charts[0].lines.len() == 1);
        assert!(charts[1].title.contains("Swap") && charts[1].lines.len() == 1);
        assert_eq!(charts[1].lines[0].len(), p.hist.len());
        assert_eq!(fmt::top_core_charts(p).len(), p.snap.cores);
        assert!(!p.cores);
        key(&mut app, KeyCode::F(2));
        assert!(top(&app).cores);
        key(&mut app, KeyCode::F(2));
        assert!(!top(&app).cores);
    }

    /// Frames are rare between snapshots, also when the filter matches nothing.
    #[test]
    fn frames_follow_the_snapshot_interval() {
        use std::time::Duration;
        let dir = tempfile::tempdir().unwrap();
        let mut app = two_panels(dir.path(), dir.path());
        with(&mut app, KeyCode::Char('p'), KeyModifiers::CONTROL);
        assert_eq!(app.tick_interval(), Duration::from_millis(100));
        top_wait(&mut app);
        let Mode::Top(p) = &mut app.mode else {
            panic!()
        };
        p.crit.min_mem = u64::MAX;
        p.refresh();
        assert!(p.rows.is_empty());
        assert!(app.tick_interval() > Duration::from_secs(1));
        key(&mut app, KeyCode::F(5));
        assert_eq!(app.tick_interval(), Duration::from_millis(100));
    }

    /// `i`: info popup of the selected process, closed by i, Esc, F10; other keys wait.
    #[test]
    fn info_popup_shows_selected_and_closes() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = two_panels(dir.path(), dir.path());
        with(&mut app, KeyCode::Char('p'), KeyModifiers::CONTROL);
        while top(&app).rows.is_empty() {
            app.tick();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let pid = top(&app).current().unwrap().pid;
        key(&mut app, KeyCode::Char('i'));
        assert_eq!(top(&app).info, Some(pid));
        let info = fmt::top_info(top(&app)).unwrap();
        assert_eq!(info.rows[0], ("PID", pid.to_string()));
        key(&mut app, KeyCode::Down);
        assert_eq!(top(&app).info, Some(pid));
        with(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
        let p = top(&app).snap.procs.iter().find(|p| p.pid == pid).unwrap();
        let want = if p.cmd.is_empty() { &p.name } else { &p.cmd };
        assert_eq!(app.copied.as_ref(), Some(want));
        assert_eq!(top(&app).sort, ProcSort::Cpu);
        key(&mut app, KeyCode::F(10));
        assert_eq!(top(&app).info, None);
        assert!(matches!(app.mode, Mode::Top(_)));
        key(&mut app, KeyCode::Char('i'));
        key(&mut app, KeyCode::Esc);
        assert_eq!(top(&app).info, None);
    }

    /// `/` popup: a minimum that is not a number keeps the popup open with the error; Esc cancels.
    #[test]
    fn filter_popup_rejects_bad_numbers() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = two_panels(dir.path(), dir.path());
        with(&mut app, KeyCode::Char('p'), KeyModifiers::CONTROL);
        key(&mut app, KeyCode::Char('/'));
        key(&mut app, KeyCode::Tab);
        key(&mut app, KeyCode::Tab);
        type_keys(&mut app, "x");
        key(&mut app, KeyCode::Enter);
        let d = top(&app).draft.as_ref().unwrap();
        assert!(d.error.as_deref().is_some_and(|e| e.starts_with("Min CPU")));
        key(&mut app, KeyCode::Esc);
        assert!(top(&app).draft.is_none() && !top(&app).crit.active());
    }

    /// A connection that cannot run commands (FTP) reports it instead of an empty list.
    #[test]
    fn process_monitor_needs_commands_on_remote() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = two_panels(dir.path(), dir.path());
        app.panels[0]
            .open_remote(tc_core::vfs::mem::Mem::new(), "/".into())
            .unwrap();
        settle(&mut app);
        with(&mut app, KeyCode::Char('p'), KeyModifiers::CONTROL);
        while matches!(app.mode, Mode::Top(_)) {
            app.tick();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(matches!(&app.mode, Mode::Message(m) if m.contains("no commands")));
    }
}
