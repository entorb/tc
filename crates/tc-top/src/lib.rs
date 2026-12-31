//! Process monitor: periodic snapshots of the local or an SSH server's processes, and kill.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use sysinfo::{
    DiskRefreshKind, Disks, Networks, Pid, ProcessRefreshKind, ProcessesToUpdate, Signal, System,
    UpdateKind, Users,
};

use tc_core::search;
use tc_core::vfs::Remote;
use tc_core::{Error, Result};

/// Default time between snapshots; CPU % is the average over it.
pub const INTERVAL: Duration = Duration::from_secs(2);
/// Cap of one remote sample's output (bounded memory against a misbehaving server).
const MAX_OUT: u64 = 16 << 20;
/// Linux `/proc` summary (each part optional), then `ps`; missing tools stay silent.
const SCRIPT: &str = "cat /proc/loadavg /proc/uptime 2>/dev/null; \
grep -E '^(MemTotal|MemAvailable|SwapTotal|SwapFree):' /proc/meminfo 2>/dev/null; \
nproc 2>/dev/null; grep '^cpu' /proc/stat 2>/dev/null; echo ---; \
cat /proc/[0-9]*/stat 2>/dev/null; echo ---; \
cat /proc/net/dev 2>/dev/null; echo ---; cat /sys/block/*/stat 2>/dev/null; echo ---; \
ps -eo pid=,user=,pcpu=,rss=,etime=,args= 2>/dev/null";

/// One process; strings are display-only, `pid` is the identity.
#[derive(Debug, Clone, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    pub cmd: String,
    pub user: String,
    /// Percent of one core (may exceed 100 for multi-threaded processes).
    pub cpu: f32,
    /// Resident memory in bytes.
    pub mem: u64,
    /// Seconds since the process started.
    pub run: u64,
}

/// System summary and process list; `0` / `None` = unknown (e.g. a non-Linux server).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    /// Total CPU usage in percent of all cores.
    pub cpu: Option<f32>,
    pub cores: usize,
    pub mem_used: u64,
    pub mem_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub load: Option<[f64; 3]>,
    pub uptime: Option<u64>,
    /// Usage of each core in percent; empty = unknown.
    pub per_core: Vec<f32>,
    /// Network received / sent bytes per second (loopback excluded).
    pub net: Option<[u64; 2]>,
    /// Disk read / written bytes per second.
    pub disk: Option<[u64; 2]>,
    pub procs: Vec<Proc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcSort {
    Pid,
    User,
    Cpu,
    Mem,
    Run,
    Name,
    Cmd,
}

impl ProcSort {
    /// Columns in table order.
    pub const ALL: [Self; 7] = [
        Self::Pid,
        Self::User,
        Self::Cpu,
        Self::Mem,
        Self::Run,
        Self::Name,
        Self::Cmd,
    ];

    /// Natural direction: CPU, memory and runtime largest first, the rest ascending.
    pub fn desc_first(self) -> bool {
        matches!(self, Self::Cpu | Self::Mem | Self::Run)
    }
}

/// Sort `procs` by `key`, ascending or `desc`; text ignores case; pid ascending on ties.
pub fn sort(procs: &mut [Proc], key: ProcSort, desc: bool) {
    procs.sort_by(|a, b| {
        let o = match key {
            ProcSort::Pid => a.pid.cmp(&b.pid),
            ProcSort::User => fold(&a.user).cmp(fold(&b.user)),
            ProcSort::Cpu => a.cpu.total_cmp(&b.cpu),
            ProcSort::Mem => a.mem.cmp(&b.mem),
            ProcSort::Run => a.run.cmp(&b.run),
            ProcSort::Name => fold(&a.name).cmp(fold(&b.name)),
            ProcSort::Cmd => fold(&a.cmd).cmp(fold(&b.cmd)),
        };
        let o = if desc { o.reverse() } else { o };
        o.then(a.pid.cmp(&b.pid))
    });
}

/// Memory summed per process name, largest first (name A-Z on ties).
pub fn mem_by_name<'a>(procs: impl Iterator<Item = &'a Proc>) -> Vec<(String, u64)> {
    let mut sums = std::collections::HashMap::<&str, u64>::new();
    for p in procs {
        *sums.entry(p.name.as_str()).or_default() += p.mem;
    }
    let mut v: Vec<(String, u64)> = sums.into_iter().map(|(n, m)| (n.to_owned(), m)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v
}

/// Lowercase chars of `s`, for case-insensitive compares without allocating.
fn fold(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().flat_map(char::to_lowercase)
}

/// Process list filter: text (lowercase; `*` = glob over each whole field) and minimums, 0 = none.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Criteria {
    pub text: String,
    /// Bytes.
    pub min_mem: u64,
    pub min_cpu: f32,
    /// Seconds.
    pub min_run: u64,
}

impl Criteria {
    pub fn active(&self) -> bool {
        *self != Criteria::default()
    }

    pub fn matches(&self, p: &Proc) -> bool {
        p.mem >= self.min_mem
            && (self.min_cpu <= 0.0 || p.cpu >= self.min_cpu)
            && p.run >= self.min_run
            && text_matches(p, &self.text)
    }
}

/// Case-insensitive substring of name, command line, user or pid. With `*` the filter is a
/// glob matched against each whole field. `filter` must be lowercase.
fn text_matches(p: &Proc, filter: &str) -> bool {
    if filter.is_empty() {
        return true;
    }
    let fields = [
        p.name.to_lowercase(),
        p.cmd.to_lowercase(),
        p.user.to_lowercase(),
        p.pid.to_string(),
    ];
    if filter.contains('*') {
        let pat: Vec<char> = filter.chars().collect();
        fields
            .iter()
            .any(|f| search::glob(&pat, &f.chars().collect::<Vec<_>>()))
    } else {
        fields.iter().any(|f| f.contains(filter))
    }
}

/// Chart values of one or more averaged snapshots; `None` = unknown.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Point {
    /// Percent of all cores.
    pub cpu: Option<f32>,
    /// Used memory, percent of the total.
    pub mem: Option<f32>,
    /// Bytes per second: received / sent, read / written.
    pub net: Option<[f32; 2]>,
    pub disk: Option<[f32; 2]>,
    /// Percent per core.
    pub cores: Vec<f32>,
}

impl Point {
    fn of(s: &Snapshot) -> Self {
        let pct = |used: u64, total: u64| (total > 0).then_some(used as f32 * 100.0 / total as f32);
        Point {
            cpu: s.cpu,
            mem: pct(s.mem_used, s.mem_total),
            net: s.net.map(|r| r.map(|v| v as f32)),
            disk: s.disk.map(|r| r.map(|v| v as f32)),
            cores: s.per_core.clone(),
        }
    }

    /// Weighted mean, `w` of `self` and `1 - w` of `o`; a value known in only one keeps it.
    fn mix(&self, o: &Point, w: f32) -> Point {
        let f = |a: Option<f32>, b: Option<f32>| match (a, b) {
            (Some(a), Some(b)) => Some(a * w + b * (1.0 - w)),
            _ => a.or(b),
        };
        let pair = |a: Option<[f32; 2]>, b: Option<[f32; 2]>| match (a, b) {
            (Some([a0, a1]), Some([b0, b1])) => {
                Some([a0 * w + b0 * (1.0 - w), a1 * w + b1 * (1.0 - w)])
            }
            _ => a.or(b),
        };
        Point {
            cpu: f(self.cpu, o.cpu),
            mem: f(self.mem, o.mem),
            net: pair(self.net, o.net),
            disk: pair(self.disk, o.disk),
            // core count changed (other server): the newer list wins
            cores: if self.cores.len() == o.cores.len() {
                (self.cores.iter().zip(&o.cores))
                    .map(|(a, b)| a * w + b * (1.0 - w))
                    .collect()
            } else {
                o.cores.clone()
            },
        }
    }
}

/// Points kept by [`History`]; at this count pairs merge into one.
pub const HISTORY_CAP: usize = 512;

/// Chart history since the monitor opened. Memory stays bounded: at [`HISTORY_CAP`] points
/// neighbors are averaged in pairs and each later point averages twice as many snapshots.
#[derive(Debug, Clone, PartialEq)]
pub struct History {
    pts: Vec<Point>,
    /// Snapshots per point.
    step: usize,
    /// Mean of the snapshots of the next point and their count.
    pending: Option<(Point, usize)>,
}

impl Default for History {
    fn default() -> Self {
        History {
            pts: Vec::new(),
            step: 1,
            pending: None,
        }
    }
}

impl History {
    pub fn push(&mut self, s: &Snapshot) {
        let p = Point::of(s);
        let (q, n) = match self.pending.take() {
            Some((q, n)) => (q.mix(&p, n as f32 / (n + 1) as f32), n + 1),
            None => (p, 1),
        };
        if n < self.step {
            self.pending = Some((q, n));
            return;
        }
        self.pts.push(q);
        if self.pts.len() >= HISTORY_CAP {
            self.pts = self
                .pts
                .chunks(2)
                .map(|c| c[0].mix(&c[c.len() - 1], 0.5))
                .collect();
            self.step *= 2;
        }
    }

    /// Oldest first, the newest partly averaged point included.
    pub fn points(&self) -> impl Iterator<Item = &Point> {
        self.pts.iter().chain(self.pending.as_ref().map(|(p, _)| p))
    }

    /// Number of [`points`](Self::points).
    pub fn len(&self) -> usize {
        self.pts.len() + usize::from(self.pending.is_some())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Snapshots averaged into one point.
    pub fn step(&self) -> usize {
        self.step
    }
}

/// Snapshots from a worker thread; dropping it ends the worker.
pub struct Sampler {
    pub rx: Receiver<Result<Snapshot>>,
    ctl: Sender<Duration>,
}

impl Sampler {
    /// Time between snapshots; the next one is taken right away.
    pub fn set_interval(&self, every: Duration) {
        let _ = self.ctl.send(every);
    }
}

/// Snapshots every `every` (CPU % averaged over it): local via sysinfo, `remote` via one shell
/// command per sample. The worker ends when the [`Sampler`] is dropped or after sending an error.
pub fn sample(remote: Option<Arc<dyn Remote>>, every: Duration) -> Sampler {
    let (tx, rx) = mpsc::channel();
    let (ctl, ctl_rx) = mpsc::channel();
    thread::spawn(move || match remote {
        Some(r) => remote_loop(r.as_ref(), &tx, &ctl_rx, every),
        None => local_loop(&tx, &ctl_rx, every),
    });
    Sampler { rx, ctl }
}

/// Wait `every` or until a new interval arrives; `false` once the sampler is dropped.
fn wait(ctl: &Receiver<Duration>, every: &mut Duration) -> bool {
    match ctl.recv_timeout(*every) {
        Ok(d) => {
            *every = d;
            true
        }
        Err(RecvTimeoutError::Timeout) => true,
        Err(RecvTimeoutError::Disconnected) => false,
    }
}

fn local_loop(tx: &Sender<Result<Snapshot>>, ctl: &Receiver<Duration>, mut every: Duration) {
    let (Ok(mut sys), Ok(users)) = (System::new(), Users::new_with_refreshed_list()) else {
        let _ = tx.send(Err(Error::Process("cannot read system information".into())));
        return;
    };
    // threads are not listed, and reading them costs more than the processes
    let kind = ProcessRefreshKind::nothing()
        .without_tasks()
        .with_cpu()
        .with_memory()
        .with_user(UpdateKind::OnlyIfNotSet)
        .with_cmd(UpdateKind::OnlyIfNotSet);
    // CPU usage is the difference between two refreshes
    sys.refresh_cpu_usage();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    let mut io = LocalIo::new();
    thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
    loop {
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        let mut snap = local_snapshot(&sys, &users);
        (snap.net, snap.disk) = io.rates();
        if tx.send(Ok(snap)).is_err() || !wait(ctl, &mut every) {
            return;
        }
    }
}

/// Network and disk counters of this computer; `None` where the OS gives none.
struct LocalIo {
    nets: Option<Networks>,
    disks: Option<Disks>,
    at: Instant,
}

impl LocalIo {
    fn new() -> Self {
        LocalIo {
            nets: Networks::new_with_refreshed_list().ok(),
            // io only: no statvfs on slow mounts
            disks: Disks::new_with_refreshed_list_specifics(
                DiskRefreshKind::nothing().with_io_usage(),
            )
            .ok(),
            at: Instant::now(),
        }
    }

    /// Network rx / tx and disk read / write bytes per second since the last call.
    fn rates(&mut self) -> (Option<[u64; 2]>, Option<[u64; 2]>) {
        let secs = self.at.elapsed().as_secs_f64();
        self.at = Instant::now();
        let per_sec = |[a, b]: [u64; 2]| [a, b].map(|v| (v as f64 / secs.max(1e-3)) as u64);
        let net = self.nets.as_mut().map(|n| {
            n.refresh(true);
            n.iter()
                .filter(|(name, _)| !is_loopback(&name.to_string_lossy()))
                .fold([0u64; 2], |[r, t], (_, d)| {
                    [
                        r.saturating_add(d.received()),
                        t.saturating_add(d.transmitted()),
                    ]
                })
        });
        let disk = self.disks.as_mut().map(|d| {
            d.refresh_specifics(true, DiskRefreshKind::nothing().with_io_usage());
            // a device mounted twice (bind mounts) counts once; sysinfo has no device id, so
            // same name and lifetime counters stand for it (distinct disks differ in counters)
            let mut seen = HashSet::new();
            d.iter()
                .filter(|d| {
                    let u = d.usage();
                    seen.insert((
                        d.name().to_owned(),
                        u.total_read_bytes,
                        u.total_written_bytes,
                    ))
                })
                .fold([0u64; 2], |[r, w], d| {
                    let u = d.usage();
                    [
                        r.saturating_add(u.read_bytes),
                        w.saturating_add(u.written_bytes),
                    ]
                })
        });
        (net.map(per_sec), disk.map(per_sec))
    }
}

/// Loopback interface: `lo`, `lo0`.., Windows "Loopback Pseudo-Interface 1"; not `local0`.
fn is_loopback(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with("loopback")
        || n.strip_prefix("lo")
            .is_some_and(|r| r.chars().all(|c| c.is_ascii_digit()))
}

fn local_snapshot(sys: &System, users: &Users) -> Snapshot {
    let procs = sys
        .processes()
        .values()
        .map(|p| Proc {
            pid: p.pid().as_u32(),
            name: p.name().to_string_lossy().into_owned(),
            cmd: p
                .cmd()
                .iter()
                .map(|a| a.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" "),
            user: p
                .user_id()
                .and_then(|u| users.get_user_by_id(u))
                .map_or_else(String::new, |u| u.name().to_owned()),
            cpu: p.cpu_usage(),
            mem: p.memory(),
            // start time unknown (kernel threads): sysinfo would report time since the epoch
            run: if p.start_time() == 0 { 0 } else { p.run_time() },
        })
        .collect();
    Snapshot {
        cpu: Some(sys.global_cpu_usage()),
        cores: sys.cpus().len(),
        mem_used: sys.used_memory(),
        mem_total: sys.total_memory(),
        swap_used: sys.used_swap(),
        swap_total: sys.total_swap(),
        load: System::load_average()
            .ok()
            .map(|l| [l.one, l.five, l.fifteen]),
        uptime: System::uptime().ok(),
        per_core: sys.cpus().iter().map(sysinfo::Cpu::usage).collect(),
        net: None,
        disk: None,
        procs,
    }
}

fn remote_loop(
    r: &dyn Remote,
    tx: &Sender<Result<Snapshot>>,
    ctl: &Receiver<Duration>,
    mut every: Duration,
) {
    let mut prev = Prev::default();
    loop {
        let snap = run(r, SCRIPT).and_then(|out| {
            let snap = parse_remote(&out, &mut prev);
            if snap.procs.is_empty() {
                return Err(Error::Process(format!(
                    "{}: `ps -eo pid,user,pcpu,rss,etime,args` gave no processes",
                    r.url()
                )));
            }
            Ok(snap)
        });
        let failed = snap.is_err();
        if tx.send(snap).is_err() || failed || !wait(ctl, &mut every) {
            return;
        }
    }
}

/// Stdout of `cmd` on the server, capped at [`MAX_OUT`].
fn run(r: &dyn Remote, cmd: &str) -> Result<String> {
    let mut buf = Vec::new();
    r.exec(cmd, &mut |out| {
        out.take(MAX_OUT)
            .read_to_end(&mut buf)
            .map_err(|e| Error::Remote(e.to_string()))?;
        Ok(())
    })?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Busy and total jiffies of the `cpu` line of `/proc/stat`.
fn cpu_stat(line: &str) -> Option<(u64, u64)> {
    let v: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()
        .ok()?;
    // server output: garbage must not overflow
    let total = v.iter().try_fold(0u64, |a, &x| a.checked_add(x))?;
    // idle + iowait
    let idle = v.get(3)?.saturating_add(*v.get(4).unwrap_or(&0));
    Some((total.saturating_sub(idle), total))
}

/// Counters of the previous remote sample, for averages and rates over the interval.
#[derive(Debug, Default)]
struct Prev {
    /// Busy and total jiffies of all cores.
    stat: Option<(u64, u64)>,
    /// Busy and total jiffies of each core.
    cores: Vec<(u64, u64)>,
    /// Used jiffies (user + system) per pid.
    procs: HashMap<u32, u64>,
    /// Seconds since boot, the clock of the rates.
    up: Option<f64>,
    /// Network received / sent bytes.
    net: Option<[u64; 2]>,
    /// Disk read / written bytes.
    disk: Option<[u64; 2]>,
}

/// Percent busy between two `(busy, total)` jiffy counters.
fn busy(a: (u64, u64), b: (u64, u64)) -> Option<f32> {
    (b.1 > a.1).then(|| (b.0.saturating_sub(a.0) as f32 * 100.0 / (b.1 - a.1) as f32).min(100.0))
}

/// Bytes per second between two counter pairs `secs` apart; `None` after a counter reset.
fn rates(a: Option<[u64; 2]>, b: Option<[u64; 2]>, secs: f64) -> Option<[u64; 2]> {
    let ([a0, a1], [b0, b1]) = (a?, b?);
    let r = |x: u64, y: u64| y.checked_sub(x).map(|d| (d as f64 / secs) as u64);
    Some([r(a0, b0)?, r(a1, b1)?])
}

/// Sum of the pairs, `None` when there is none or it overflows (server garbage).
fn sum_pairs(it: impl Iterator<Item = [u64; 2]>) -> Option<[u64; 2]> {
    let mut sum: Option<[u64; 2]> = None;
    for [a, b] in it {
        let [s0, s1] = sum.unwrap_or([0, 0]);
        sum = Some([s0.checked_add(a)?, s1.checked_add(b)?]);
    }
    sum
}

/// Received and sent bytes of all interfaces but `lo` in `/proc/net/dev`.
fn parse_net(text: &str) -> Option<[u64; 2]> {
    sum_pairs(text.lines().filter_map(|l| {
        let (name, rest) = l.split_once(':')?;
        if name.trim() == "lo" {
            return None;
        }
        let f: Vec<&str> = rest.split_whitespace().collect();
        Some([f.first()?.parse().ok()?, f.get(8)?.parse().ok()?])
    }))
}

/// Read and written bytes of `/sys/block/*/stat` lines (sectors are 512 bytes).
fn parse_disk(text: &str) -> Option<[u64; 2]> {
    sum_pairs(text.lines().filter_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        let sectors = |i: usize| f.get(i)?.parse::<u64>().ok()?.checked_mul(512);
        Some([sectors(2)?, sectors(6)?])
    }))
}

/// Pid and used jiffies (utime + stime) of a `/proc/<pid>/stat` line.
fn proc_stat(line: &str) -> Option<(u32, u64)> {
    let (pid, rest) = line.split_once(' ')?;
    // the name in parentheses may hold spaces; utime and stime are fields 14 and 15
    let mut f = rest.rsplit_once(')')?.1.split_whitespace().skip(11);
    let used = (f.next()?.parse::<u64>().ok()?).checked_add(f.next()?.parse().ok()?)?;
    Some((pid.parse().ok()?, used))
}

/// Parse the output of [`SCRIPT`]; CPU % of the system and of each process is the average since
/// `prev`, which is updated. Without `/proc` (or on the first sample) processes keep `ps` CPU %.
fn parse_remote(out: &str, prev: &mut Prev) -> Snapshot {
    let mut parts = out.splitn(5, "---\n");
    let mut part = || parts.next().unwrap_or_default();
    let (head, stats, net, disk, list) = (part(), part(), part(), part(), part());
    let (mut s, mut next) = parse_head(head);
    next.procs = stats.lines().filter_map(proc_stat).collect();
    next.net = parse_net(net);
    next.disk = parse_disk(disk);
    s.procs = list.lines().filter_map(parse_ps).collect();
    let cores = s.cores.max(next.cores.len());
    if let (Some((b0, t0)), Some((b1, t1))) = (prev.stat, next.stat)
        && t1 > t0
    {
        s.cpu = busy((b0, t0), (b1, t1));
        // per core, like ps and top
        let per_core = 100.0 * cores.max(1) as f32 / (t1 - t0) as f32;
        for p in &mut s.procs {
            if let Some(&u1) = next.procs.get(&p.pid) {
                if let Some(&u0) = prev.procs.get(&p.pid) {
                    p.cpu = u1.saturating_sub(u0) as f32 * per_core;
                } else if !prev.procs.is_empty() {
                    // started since the previous sample: credit its lifetime jiffies to this interval
                    p.cpu = u1 as f32 * per_core;
                }
            } else if !next.procs.is_empty() {
                // started after /proc/<pid>/stat was read (such as `ps` itself): ps's pcpu
                // divides by a sub-second lifetime and spikes well past 100%
                p.cpu = 0.0;
            }
        }
    } else if !next.procs.is_empty() {
        for p in &mut s.procs {
            if !next.procs.contains_key(&p.pid) {
                p.cpu = 0.0;
            }
        }
    }
    if cores > 0 {
        let cap = 100.0 * cores as f32;
        for p in &mut s.procs {
            p.cpu = p.cpu.clamp(0.0, cap);
        }
    }
    if prev.cores.len() == next.cores.len() {
        s.per_core = (prev.cores.iter().zip(&next.cores))
            .map(|(&a, &b)| busy(a, b).unwrap_or(0.0))
            .collect();
    }
    if let (Some(u0), Some(u1)) = (prev.up, next.up)
        && u1 > u0
    {
        s.net = rates(prev.net, next.net, u1 - u0);
        s.disk = rates(prev.disk, next.disk, u1 - u0);
    }
    *prev = next;
    s
}

/// Summary part of [`SCRIPT`]; the counters (CPU, uptime) go into a fresh [`Prev`].
fn parse_head(head: &str) -> (Snapshot, Prev) {
    let mut s = Snapshot::default();
    let mut prev = Prev::default();
    let (mut avail, mut swap_free) = (0, 0);
    for line in head.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let kib = || {
            let v = f.get(1).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            v.saturating_mul(1024)
        };
        match f.as_slice() {
            ["cpu", ..] => prev.stat = cpu_stat(line),
            [c, ..] if c.starts_with("cpu") => prev.cores.extend(cpu_stat(line)),
            ["MemTotal:", ..] => s.mem_total = kib(),
            ["MemAvailable:", ..] => avail = kib(),
            ["SwapTotal:", ..] => s.swap_total = kib(),
            ["SwapFree:", ..] => swap_free = kib(),
            [a, b, c, tasks, _] if tasks.contains('/') => {
                s.load = a
                    .parse()
                    .ok()
                    .zip(b.parse().ok())
                    .zip(c.parse().ok())
                    .map(|((a, b), c)| [a, b, c]);
            }
            [up, _] => {
                prev.up = up.parse::<f64>().ok().filter(|u| u.is_finite());
                s.uptime = prev.up.map(|u| u as u64);
            }
            [n] => s.cores = n.parse().unwrap_or(0),
            _ => {}
        }
    }
    s.mem_used = s.mem_total.saturating_sub(avail);
    s.swap_used = s.swap_total.saturating_sub(swap_free);
    (s, prev)
}

/// One `ps -eo pid=,user=,pcpu=,rss=,args=` line.
fn parse_ps(line: &str) -> Option<Proc> {
    let mut it = line.split_whitespace();
    let pid = it.next()?.parse().ok()?;
    let user = it.next()?.to_owned();
    let cpu = it.next()?.parse().ok()?;
    let mem = it.next()?.parse::<u64>().ok()?.checked_mul(1024)?;
    let run = parse_etime(it.next()?)?;
    let cmd = it.collect::<Vec<_>>().join(" ");
    let first = cmd.split(' ').next().unwrap_or_default();
    let name = first.rsplit('/').next().unwrap_or(first).to_owned();
    Some(Proc {
        pid,
        name,
        cmd,
        user,
        cpu,
        mem,
        run,
    })
}

/// Elapsed time of `ps` (`[[dd-]hh:]mm:ss`) in seconds.
fn parse_etime(s: &str) -> Option<u64> {
    let (days, hms) = match s.split_once('-') {
        Some((d, rest)) => (d.parse::<u64>().ok()?, rest),
        None => (0, s),
    };
    let parts: Vec<u64> = hms
        .split(':')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let hms = parts
        .iter()
        .try_fold(0u64, |acc, &p| acc.checked_mul(60)?.checked_add(p))?;
    days.checked_mul(86_400)?.checked_add(hms)
}

/// Send SIGTERM (`force`: SIGKILL) to `pid`, locally or on the `remote` server. Locally the
/// process must still be called `name` (the pid may have been reused since the snapshot).
// shortcut: no name check on servers (`ps comm` is truncated), upgrade by comparing start times
pub fn kill(remote: Option<&dyn Remote>, pid: u32, name: &str, force: bool) -> Result<()> {
    let Some(r) = remote else {
        return kill_local(pid, name, force);
    };
    let sig = if force { "KILL" } else { "TERM" };
    // exec reports no exit status, so success is echoed
    let out = run(r, &format!("kill -{sig} {pid} 2>&1 && echo ok"))?;
    match out.trim().strip_suffix("ok") {
        Some("") => Ok(()),
        _ => Err(Error::Process(format!("kill {pid}: {}", out.trim()))),
    }
}

fn kill_local(pid: u32, name: &str, force: bool) -> Result<()> {
    let id = Pid::from_u32(pid);
    let mut sys = System::new().map_err(|e| Error::Process(e.to_string()))?;
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[id]),
        true,
        ProcessRefreshKind::nothing(),
    );
    let p = sys
        .process(id)
        .ok_or_else(|| Error::Process(format!("process {pid} is gone")))?;
    let now = p.name().to_string_lossy();
    if now != name {
        return Err(Error::Process(format!("process {pid} is now {now}")));
    }
    let sig = if force { Signal::Kill } else { Signal::Term };
    // no SIGTERM on Windows: kill() terminates there
    if p.kill_with(sig).unwrap_or_else(|| p.kill()) {
        Ok(())
    } else {
        Err(Error::Process(format!(
            "cannot signal process {pid} (permission?)"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        HISTORY_CAP, History, INTERVAL, Prev, ProcSort, Snapshot, kill, parse_ps, parse_remote,
        sample, sort,
    };
    use std::time::{Duration, Instant};

    /// Threads are no processes: the list holds this process once and none of its threads.
    #[cfg(target_os = "linux")]
    #[test]
    fn local_sample_lists_no_threads() {
        let tid = std::thread::spawn(|| {
            let me = std::fs::read_link("/proc/thread-self").unwrap();
            let sampler = sample(None, INTERVAL);
            let snap = sampler.rx.recv().unwrap().unwrap();
            let tid: u32 = me.file_name().unwrap().to_str().unwrap().parse().unwrap();
            (tid, snap)
        });
        let (tid, snap) = tid.join().unwrap();
        assert!(snap.procs.iter().any(|p| p.pid == std::process::id()));
        assert!(!snap.procs.iter().any(|p| p.pid == tid));
    }

    fn p(pid: u32, name: &str, cpu: f32, mem: u64) -> super::Proc {
        super::Proc {
            pid,
            name: name.into(),
            cmd: format!("/bin/{name} --x"),
            user: "root".into(),
            cpu,
            mem,
            run: 0,
        }
    }

    fn m(x: &super::Proc, text: &str) -> bool {
        super::Criteria {
            text: text.into(),
            ..Default::default()
        }
        .matches(x)
    }

    #[test]
    fn sorts_largest_first() {
        let mut v = vec![p(3, "b", 1.0, 10), p(1, "C", 5.0, 30), p(2, "a", 3.0, 20)];
        let pids = |v: &[super::Proc]| v.iter().map(|p| p.pid).collect::<Vec<_>>();
        sort(&mut v, ProcSort::Cpu, true);
        assert_eq!(pids(&v), [1, 2, 3]);
        sort(&mut v, ProcSort::Mem, true);
        assert_eq!(pids(&v), [1, 2, 3]);
        let mut v = vec![p(3, "b", 1.0, 10), p(2, "a", 1.0, 20)];
        sort(&mut v, ProcSort::Mem, true);
        assert_eq!(pids(&v), [2, 3]);
        sort(&mut v, ProcSort::Cpu, true);
        assert_eq!(pids(&v), [2, 3]);
        let mut v = vec![p(3, "b", 1.0, 10), p(2, "a", 1.0, 20)];
        v[0].run = 90;
        v[1].run = 30;
        sort(&mut v, ProcSort::Run, true);
        assert_eq!(pids(&v), [3, 2]);
        // text: A-Z ignoring case
        let mut v = vec![p(3, "b", 1.0, 10), p(1, "C", 5.0, 30), p(2, "a", 3.0, 20)];
        sort(&mut v, ProcSort::Name, false);
        assert_eq!(pids(&v), [2, 3, 1]);
        sort(&mut v, ProcSort::Cmd, false);
        assert_eq!(pids(&v), [2, 3, 1]);
        sort(&mut v, ProcSort::Name, true);
        assert_eq!(pids(&v), [1, 3, 2]);
        sort(&mut v, ProcSort::Cpu, false);
        assert_eq!(pids(&v), [3, 2, 1]);
        sort(&mut v, ProcSort::Pid, true);
        assert_eq!(pids(&v), [3, 2, 1]);
    }

    #[test]
    fn mem_summed_per_name() {
        let v = [
            p(1, "b", 0.0, 10),
            p(2, "a", 0.0, 5),
            p(3, "b", 0.0, 7),
            p(4, "c", 0.0, 17),
        ];
        let g = super::mem_by_name(v.iter());
        let want = [("b", 17), ("c", 17), ("a", 5)].map(|(n, m)| (n.to_owned(), m));
        assert_eq!(g, want);
    }

    #[test]
    fn filter_matches_fields() {
        let x = p(42, "Firefox", 0.0, 0);
        assert!(m(&x, ""));
        assert!(m(&x, "fire"));
        assert!(m(&x, "--x"));
        assert!(m(&x, "roo"));
        assert!(m(&x, "42"));
        assert!(!m(&x, "chrome"));
        assert!(m(&x, "fire*"));
        assert!(m(&x, "f*x"));
        assert!(m(&x, "*--x"));
        assert!(m(&x, "4*"));
        assert!(m(&x, "*2"));
        assert!(!m(&x, "*chrome*"));
        assert!(!m(&x, "ire*"));
    }

    #[test]
    fn minimums_apply_with_text() {
        let mut x = p(42, "Firefox", 5.0, 200 << 20);
        x.run = 600;
        let c = |mem, cpu, run| super::Criteria {
            text: "fire".into(),
            min_mem: mem,
            min_cpu: cpu,
            min_run: run,
        };
        assert!(c(100 << 20, 5.0, 600).matches(&x));
        assert!(!c(300 << 20, 0.0, 0).matches(&x));
        assert!(!c(0, 6.0, 0).matches(&x));
        assert!(!c(0, 0.0, 601).matches(&x));
        assert!(!c(0, 0.0, 0).matches(&p(1, "bash", 9.0, 0)));
        assert!(!super::Criteria::default().active());
    }

    #[test]
    fn loopback_names() {
        use super::is_loopback;
        assert!(
            is_loopback("lo") && is_loopback("lo0") && is_loopback("Loopback Pseudo-Interface 1")
        );
        assert!(!is_loopback("local0") && !is_loopback("eth0") && !is_loopback("long"));
    }

    #[test]
    fn parses_etime() {
        use super::parse_etime;
        assert_eq!(parse_etime("05:07"), Some(307));
        assert_eq!(parse_etime("01:02:03"), Some(3723));
        assert_eq!(parse_etime("2-01:00:00"), Some(176_400));
        assert_eq!(parse_etime("7"), None);
        assert_eq!(parse_etime("x:01"), None);
    }

    #[test]
    fn parses_linux_server() {
        let first = "cpu  100 0 100 800 0 0 0 0\ncpu0 50 0 50 400\ncpu1 50 0 50 400\n\
0.50 0.25 0.10 2/300 999\n1000.5 3000.1\n\
MemTotal: 1000 kB\nMemAvailable: 400 kB\nSwapTotal: 100 kB\nSwapFree: 100 kB\n4\n---\n\
77 (my prog) S 1 77 77 0 -1 4194304 100 0 0 0 30 10 0 0 20 0 1 0\n---\n\
Inter-|   Receive |  Transmit\n face |bytes packets|bytes\n\
    lo: 9999 1 0 0 0 0 0 0 9999 1 0 0 0 0 0 0\n\
  eth0: 1000 10 0 0 0 0 0 0 2000 20 0 0 0 0 0 0\n---\n\
 10 0 100 0 5 0 200 0 0 0 0\n---\n\
    1 root      0.0  1200 00:01 /sbin/init splash\n  77 alice    12.5   800 02:05 /usr/bin/my prog -v\n";
        let mut prev = Prev::default();
        let s = parse_remote(first, &mut prev);
        assert_eq!(s.cpu, None);
        assert_eq!((s.net, s.disk, s.per_core.len()), (None, None, 0));
        assert_eq!(prev.stat, Some((200, 1000)));
        assert_eq!(prev.net, Some([1000, 2000]));
        assert_eq!(prev.disk, Some([100 * 512, 200 * 512]));
        assert_eq!(prev.procs.get(&77), Some(&40));
        assert_eq!(s.load, Some([0.5, 0.25, 0.1]));
        assert_eq!(s.uptime, Some(1000));
        assert_eq!((s.mem_used, s.mem_total), (600 * 1024, 1000 * 1024));
        assert_eq!((s.swap_used, s.swap_total), (0, 100 * 1024));
        assert_eq!(s.cores, 4);
        assert_eq!(s.procs.len(), 2);
        assert_eq!(s.procs[1].name, "my");
        assert_eq!(s.procs[1].cmd, "/usr/bin/my prog -v");
        assert_eq!(
            (s.procs[1].cpu, s.procs[1].mem, s.procs[1].run),
            (12.5, 800 * 1024, 125)
        );
        // 100 of 200 more jiffies busy; pid 77 used 20 of 200 / 4 cores per core
        let next = first
            .replace("cpu  100 0 100 800", "cpu  200 0 100 900")
            .replace(" 30 10 ", " 45 15 ")
            .replace("cpu0 50 0 50 400", "cpu0 150 0 50 400")
            .replace("1000.5 3000.1", "1002.5 3000.1")
            .replace("eth0: 1000", "eth0: 5000")
            .replace("10 0 100 0 5 0 200 ", "10 0 104 0 5 0 200 ");
        let s = parse_remote(&next, &mut prev);
        assert_eq!(s.cpu, Some(50.0));
        assert_eq!(s.per_core, [100.0, 0.0]);
        // 4000 bytes received and 4 sectors read in 2 s
        assert_eq!(s.net, Some([2000, 0]));
        assert_eq!(s.disk, Some([1024, 0]));
        // a counter going back (reset) gives no rate
        let reset = next
            .replace("eth0: 5000", "eth0: 1")
            .replace("1002.5", "1004.5");
        assert_eq!(parse_remote(&reset, &mut prev).net, None);
        assert_eq!((s.procs[0].cpu, s.procs[1].cpu), (0.0, 40.0));
    }

    #[test]
    fn remote_cpu_clamped_to_cores_and_ps_spike_zeroed() {
        let head = "cpu  100 0 100 800 0 0 0 0\n4\n";
        let first = format!(
            "{head}---\n\
             77 (work) S 1 77 77 0 -1 4194304 100 0 0 0 10 0 0 0 20 0 1 0\n\
             ---\n---\n---\n\
             77 alice 500.0 800 02:05 /usr/bin/work\n\
             999 alice 300.0 100 00:00 ps -eo pid=,user=,pcpu=,rss=,etime=,args=\n"
        );
        let mut prev = Prev::default();
        let s1 = parse_remote(&first, &mut prev);
        // first sample: pid 77 clamped to 400% (4 cores), ps itself (not in /proc/*/stat) is 0%
        assert_eq!((s1.procs[0].cpu, s1.procs[1].cpu), (400.0, 0.0));

        // second sample: 200 total jiffies elapsed, pid 77 used 250 jiffies (skew -> 500%) -> 400%
        // pid 88 is new in /proc/*/stat with 20 jiffies -> 20 * 100 * 4 / 200 = 40%
        // pid 1000 is ps itself (not in /proc/*/stat) reporting 300% -> 0%
        let second = "cpu  200 0 100 900 0 0 0 0\n4\n---\n\
             77 (work) S 1 77 77 0 -1 4194304 100 0 0 0 260 0 0 0 20 0 1 0\n\
             88 (new) S 1 88 88 0 -1 4194304 100 0 0 0 20 0 0 0 20 0 1 0\n\
             ---\n---\n---\n\
             77 alice 10.0 800 02:07 /usr/bin/work\n\
             88 alice 99.0 200 00:01 /usr/bin/new\n\
             1000 alice 300.0 100 00:00 ps -eo pid=,user=,pcpu=,rss=,etime=,args=\n";
        let s2 = parse_remote(second, &mut prev);
        assert_eq!(
            (s2.procs[0].cpu, s2.procs[1].cpu, s2.procs[2].cpu),
            (400.0, 40.0, 0.0)
        );
    }

    #[test]
    fn missing_proc_baseline_keeps_ps_fallback() {
        let mut prev = Prev::default();
        // sample 1: valid /proc/stat, but /proc/[0-9]*/stat failed (empty)
        let first = "cpu  100 0 100 800 0 0 0 0\n4\n---\n---\n---\n---\n\
             77 alice 0.5 800 99:00 /usr/bin/idle\n";
        parse_remote(first, &mut prev);
        assert!(prev.stat.is_some() && prev.procs.is_empty());

        // sample 2: idle long-lived process has 10_000 lifetime jiffies; must keep ps fallback (0.5%)
        let second = "cpu  200 0 100 1500 0 0 0 0\n4\n---\n\
             77 (idle) S 1 77 77 0 -1 4194304 100 0 0 0 10000 0 0 0 20 0 1 0\n\
             ---\n---\n---\n\
             77 alice 0.5 800 99:02 /usr/bin/idle\n\
             1000 alice 300.0 100 00:00 ps -eo pid=,user=,pcpu=,rss=,etime=,args=\n";
        let s2 = parse_remote(second, &mut prev);
        assert_eq!((s2.procs[0].cpu, s2.procs[1].cpu), (0.5, 0.0));
    }

    #[test]
    fn parses_server_without_proc() {
        let mut prev = Prev::default();
        let s = parse_remote(
            "---\n---\n---\n---\n  5 bob 1.0 10 00:07 [kthread]\nbad line\n",
            &mut prev,
        );
        assert_eq!(prev.stat, None);
        assert_eq!(
            Snapshot {
                procs: Vec::new(),
                ..s.clone()
            },
            Snapshot::default()
        );
        assert_eq!(
            s.procs,
            vec![parse_ps("5 bob 1.0 10 00:07 [kthread]").unwrap()]
        );
    }

    #[test]
    fn huge_server_numbers_do_not_overflow() {
        let max = u64::MAX;
        let head = format!("cpu {max} {max} 0 0\nMemTotal: {max} kB\n");
        let out = format!(
            "{head}---\n1 (x) S {}\n---\nx: {max} 0 0 0 0 0 0 0 {max}\ny: 1 0 0 0 0 0 0 0 1\n---\n0 0 {max} 0 0 0 0\n---\n1 a 0 {max} 1-00:00\n",
            "0 ".repeat(20)
        );
        let s = parse_remote(&out, &mut Prev::default());
        assert_eq!(s.mem_total, u64::MAX);
        assert!(s.procs.is_empty());
        assert_eq!(
            super::parse_net(&format!("x: {max} 0 0 0 0 0 0 0 1\ny: 1 0 0 0 0 0 0 0 1\n")),
            None
        );
        assert_eq!(super::parse_disk(&format!("0 0 {max} 0 0 0 0\n")), None);
        assert_eq!(super::cpu_stat(&format!("cpu {max} 1 0 0")), None);
        assert_eq!(super::parse_etime(&format!("{max}-00:00")), None);
    }

    #[test]
    fn samples_own_process() {
        let s = sample(None, INTERVAL);
        let snap = s.rx.recv().unwrap().unwrap();
        assert!(snap.procs.iter().any(|p| p.pid == std::process::id()));
        assert!(snap.mem_total > 0 && snap.cores > 0);
        assert_eq!(snap.per_core.len(), snap.cores);
        // a new interval wakes the worker at once
        let t = Instant::now();
        s.set_interval(Duration::from_millis(50));
        s.rx.recv().unwrap().unwrap();
        s.rx.recv().unwrap().unwrap();
        assert!(t.elapsed() < INTERVAL);
    }

    #[test]
    fn history_merges_pairs_and_keeps_order() {
        let snap = |cpu: f32| Snapshot {
            cpu: Some(cpu),
            per_core: vec![cpu],
            ..Snapshot::default()
        };
        let mut h = History::default();
        for i in 0..HISTORY_CAP {
            h.push(&snap(i as f32));
        }
        assert_eq!((h.len(), h.step()), (HISTORY_CAP / 2, 2));
        let cpus: Vec<f32> = h.points().filter_map(|p| p.cpu).collect();
        assert_eq!(&cpus[..2], [0.5, 2.5]);
        assert!(cpus.is_sorted());
        // two more snapshots make one point: their mean
        h.push(&snap(1000.0));
        assert_eq!(h.len(), HISTORY_CAP / 2 + 1);
        h.push(&snap(2000.0));
        assert_eq!(h.len(), HISTORY_CAP / 2 + 1);
        let last = h.points().last().unwrap();
        assert_eq!((last.cpu, last.mem), (Some(1500.0), None));
        assert_eq!(last.cores, [1500.0]);
        // another core count (other server): no panic, the newer list wins
        h.push(&Snapshot::default());
        h.push(&snap(1.0));
        assert_eq!(h.points().last().unwrap().cores, [1.0]);
    }

    #[cfg(unix)]
    #[test]
    fn kills_local_process() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        assert!(kill(None, child.id(), "other", false).is_err());
        kill(None, child.id(), "sleep", false).unwrap();
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn kill_unknown_pid_fails() {
        assert!(kill(None, u32::MAX - 1, "x", true).is_err());
    }
}
