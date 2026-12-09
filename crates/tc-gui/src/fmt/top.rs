//! Process monitor (Top) texts and charts.

use super::{fit, thousands};
use crate::app::Top;
use tc_core::cmdline::LineEdit;
use tc_core::edit::human;
use tc_core::top::{Criteria, History, Point, Proc, ProcSort};

/// Process monitor title: source, sort and filter.
pub fn top_title(p: &Top) -> String {
    let src = p.remote.as_ref().map_or("local", |r| r.url());
    let key = match p.sort {
        ProcSort::Pid => "pid",
        ProcSort::User => "user",
        ProcSort::Cpu => "cpu",
        ProcSort::Mem => "mem",
        ProcSort::Run => "run",
        ProcSort::Name => "name",
        ProcSort::Cmd => "cmd",
    };
    let t = format!("{src} [{key}] [every {}s]", p.every.as_secs_f64());
    t + &proc_filter_tag(&p.crit)
}

/// Summary line: CPU, memory, swap, load and process count; `-` = unknown.
pub fn top_header(p: &Top) -> String {
    let s = &p.snap;
    let mem = |used, total| match total {
        0 => "-".to_owned(),
        _ => format!("{} / {}", human(used), human(total)),
    };
    let cpu = s.cpu.map_or_else(|| "-".to_owned(), |c| format!("{c:.0}%"));
    let cores = if s.cores > 0 {
        format!(" of {} cores", s.cores)
    } else {
        String::new()
    };
    let load = s.load.map_or_else(
        || "-".to_owned(),
        |[a, b, c]| format!("{a:.2} {b:.2} {c:.2}"),
    );
    format!(
        "CPU {cpu}{cores}  Mem {}  Swap {}  Load {load} (1/5/15 min)  {} processes",
        mem(s.mem_used, s.mem_total),
        mem(s.swap_used, s.swap_total),
        thousands(s.procs.len() as u64)
    )
}

/// One process monitor chart: title with the current values, lines (oldest point first) drawn
/// from 0 to `max`; no lines = unknown on this system.
#[derive(Debug, PartialEq)]
pub struct Chart {
    pub title: String,
    pub lines: Vec<Vec<f32>>,
    pub max: f32,
}

/// Series of `f` over the history; empty when no point knows the value.
fn series(h: &History, f: impl Fn(&Point) -> Option<f32>) -> Vec<f32> {
    if h.points().all(|p| f(p).is_none()) {
        return Vec::new();
    }
    h.points().map(|p| f(p).unwrap_or(0.0)).collect()
}

/// Rate chart (bytes per second), scaled to its largest value (at least 1 KiB/s).
fn rate_chart(
    name: &str,
    [a, b]: [&str; 2],
    now: Option<[u64; 2]>,
    h: &History,
    f: impl Fn(&Point) -> Option<[f32; 2]>,
) -> Chart {
    let title = match now {
        Some([x, y]) => format!("{name}  {a} {}/s  {b} {}/s", human(x), human(y)),
        None => format!("{name}  -"),
    };
    let lines: Vec<Vec<f32>> = [0, 1]
        .map(|i| series(h, |p| f(p).map(|v| v[i])))
        .into_iter()
        .filter(|l| !l.is_empty())
        .collect();
    let max = lines.iter().flatten().fold(1024.0_f32, |m, &v| m.max(v));
    Chart { title, lines, max }
}

/// Charts above the process list: CPU, memory and swap, network, disk.
pub fn top_charts(p: &Top) -> [Chart; 4] {
    let (s, h) = (&p.snap, &p.hist);
    let pct = |used: u64, total: u64| match total {
        0 => "-".to_owned(),
        _ => format!("{:.0}%", used as f64 * 100.0 / total as f64),
    };
    let mem = Chart {
        title: format!(
            "Mem {}  Swap {}",
            pct(s.mem_used, s.mem_total),
            pct(s.swap_used, s.swap_total)
        ),
        lines: vec![series(h, |p| p.mem)]
            .into_iter()
            .filter(|l| !l.is_empty())
            .collect(),
        max: 100.0,
    };
    [
        Chart {
            title: format!(
                "CPU {}",
                s.cpu.map_or_else(|| "-".to_owned(), |c| format!("{c:.0}%"))
            ),
            lines: vec![series(h, |p| p.cpu)]
                .into_iter()
                .filter(|l| !l.is_empty())
                .collect(),
            max: 100.0,
        },
        mem,
        rate_chart("Network", ["Rx", "Tx"], s.net, h, |p| p.net),
        rate_chart("Disk", ["R", "W"], s.disk, h, |p| p.disk),
    ]
}

/// One small chart per core, titled with its number and current usage.
pub fn top_core_charts(p: &Top) -> Vec<Chart> {
    (p.snap.per_core.iter().enumerate())
        .map(|(i, now)| Chart {
            title: format!("{i}: {now:.0}%"),
            lines: vec![series(&p.hist, |q| q.cores.get(i).copied())],
            max: 100.0,
        })
        .collect()
}

/// Column titles matching [`proc_row`].
pub const PROC_COLS: &str = "    PID USER        CPU%      MEM      Min  COMMAND";

/// Sort key ('c', 'm') of the [`PROC_COLS`] title at char column `col`; other columns do not sort.
pub fn proc_col_key(col: usize) -> Option<char> {
    match col {
        18..=24 => Some('c'),
        25..=33 => Some('m'),
        34..=42 => Some('r'),
        _ => None,
    }
}

/// Open prompt of the process monitor: label and text being typed.
pub fn top_prompt(p: &Top) -> Option<(&'static str, &LineEdit)> {
    p.every_edit
        .as_ref()
        .map(|l| ("update every (seconds)> ", l))
}

/// Filter part of the process monitor title: ` [filter: fire, mem>=100MB]`, empty if none.
pub fn proc_filter_tag(c: &Criteria) -> String {
    if !c.active() {
        return String::new();
    }
    let mut parts = Vec::new();
    if !c.text.is_empty() {
        parts.push(c.text.clone());
    }
    if c.min_mem > 0 {
        parts.push(format!("mem>={}MB", c.min_mem as f64 / 1_048_576.0));
    }
    if c.min_cpu > 0.0 {
        parts.push(format!("cpu>={}%", c.min_cpu));
    }
    if c.min_run > 0 {
        parts.push(format!("run>={}min", c.min_run as f64 / 60.0));
    }
    format!(" [filter: {}]", parts.join(", "))
}

/// Process row: pid, user, CPU%, memory, name and command line.
pub fn proc_row(p: &Proc) -> String {
    let cmd = if p.cmd.is_empty() || p.cmd == p.name {
        p.name.clone()
    } else {
        format!("{}  {}", p.name, p.cmd)
    };
    format!(
        "{:>7} {} {:>5.1} {:>8} {:>8}  {cmd}",
        p.pid,
        fit(&p.user, 10),
        p.cpu,
        human(p.mem),
        p.run / 60
    )
}

/// Footer: kill result or keys; `loading` before the first snapshot.
pub fn top_footer(p: &Top) -> String {
    if !p.status.is_empty() {
        return p.status.clone();
    }
    if p.snap.procs.is_empty() {
        return "loading...".into();
    }
    String::new()
}

/// Info popup of the process monitor: title and label / value rows.
pub struct ProcInfo {
    pub title: String,
    pub rows: Vec<(&'static str, String)>,
}

/// Info popup rows of the process under the info cursor; `None` while the popup is closed.
pub fn top_info(p: &Top) -> Option<ProcInfo> {
    let pid = p.info?;
    let title = format!(" Process {pid} ");
    let Some(q) = p.snap.procs.iter().find(|q| q.pid == pid) else {
        return Some(ProcInfo {
            title,
            rows: vec![("Status", "ended".into())],
        });
    };
    let s = &p.snap;
    let of_cores = match s.cores {
        0 => String::new(),
        n => format!(" ({:.1} % of all {n} cores)", q.cpu / n as f32),
    };
    let of_mem = match s.mem_total {
        0 => String::new(),
        t => format!(
            " ({:.1} % of {})",
            q.mem as f64 * 100.0 / t as f64,
            human(t)
        ),
    };
    let or_dash = |v: &str| {
        if v.is_empty() {
            "-".to_owned()
        } else {
            v.to_owned()
        }
    };
    let rows = vec![
        ("PID", q.pid.to_string()),
        ("Name", q.name.clone()),
        ("Command", or_dash(&q.cmd)),
        ("User", or_dash(&q.user)),
        ("CPU", format!("{:.1} % of one core{of_cores}", q.cpu)),
        (
            "Memory",
            format!("{} ({} bytes){of_mem}", human(q.mem), thousands(q.mem)),
        ),
        ("Runtime", format!("{} ({} min)", clock(q.run), q.run / 60)),
    ];
    Some(ProcInfo { title, rows })
}

/// `[d d ]hh:mm:ss` of a runtime in seconds.
fn clock(secs: u64) -> String {
    let (d, h, m, s) = (
        secs / 86_400,
        secs % 86_400 / 3600,
        secs % 3600 / 60,
        secs % 60,
    );
    if d > 0 {
        format!("{d} d {h:02}:{m:02}:{s:02}")
    } else {
        format!("{h:02}:{m:02}:{s:02}")
    }
}

/// Kill question for the process monitor.
pub fn top_confirm(pid: u32, name: &str) -> String {
    format!("Kill {pid} {name}?\n\n[t] Terminate (SIGTERM)   [k] Kill (SIGKILL)   [Esc] Cancel")
}

#[cfg(test)]
mod tests {
    use super::{History, PROC_COLS, proc_col_key, rate_chart};
    use tc_core::top::Snapshot;

    /// Every column title maps to its sort key, the user column to none.
    #[test]
    fn proc_title_columns_sort() {
        let at = |t: &str| proc_col_key(PROC_COLS.find(t).unwrap());
        assert_eq!(
            ["PID", "USER", "CPU%", "MEM", "COMMAND"].map(at),
            [None, None, Some('c'), Some('m'), None]
        );
        assert_eq!(at("Min"), Some('r'));
    }

    /// Rate charts: unknown shows `-` and no lines, known scales to the largest value.
    #[test]
    fn rate_chart_titles_and_scale() {
        let mut h = History::default();
        h.push(&Snapshot::default());
        let c = rate_chart("Net", ["in", "out"], None, &h, |p| p.net);
        assert_eq!((c.title.as_str(), c.lines.len()), ("Net  -", 0));
        h.push(&Snapshot {
            net: Some([4096, 10]),
            ..Snapshot::default()
        });
        let c = rate_chart("Net", ["in", "out"], Some([4096, 10]), &h, |p| p.net);
        assert_eq!(c.title, "Net  in 4.0 K/s  out 10 B/s");
        assert_eq!(c.lines, [vec![0.0, 4096.0], vec![0.0, 10.0]]);
        assert_eq!(c.max, 4096.0);
    }
}
