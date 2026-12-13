//! Dir Size (ncdu) texts and treemap colors.

use super::thousands;
use crate::app::Ncdu;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::SystemTime;
use tc_core::edit::human;
use tc_core::ncdu::treemap::Kind as TileKind;
use tc_core::ncdu::{self, Node};

/// Treemap tile color of a file type, darkened 18% per `shade` step (nested or alternating tiles).
pub fn kind_rgb(k: TileKind, shade: u8) -> (u8, u8, u8) {
    let (r, g, b) = match k {
        TileKind::Dir => (96, 96, 112),
        TileKind::Image => (230, 200, 60),
        TileKind::Video => (200, 90, 200),
        TileKind::Audio => (80, 190, 210),
        TileKind::Archive => (90, 180, 90),
        TileKind::Document => (80, 120, 220),
        TileKind::Code => (230, 140, 60),
        TileKind::Exec => (210, 70, 70),
        TileKind::Other => (170, 170, 170),
    };
    let f = (1.0 - 0.18 * f32::from(shade.min(4))).max(0.0);
    let d = |c: u8| (f32::from(c) * f) as u8;
    (d(r), d(g), d(b))
}

/// Dir Size row cells.
pub struct NcduCols {
    pub marked: bool,
    pub value: String,
    /// Share of the browsed directory, 0..=1.
    pub share: f64,
    pub name: String,
}

pub fn ncdu_cols(st: &Ncdu, n: &Node) -> NcduCols {
    let value = |n: &Node| if st.by_files { n.files } else { n.size };
    let total = value(st.current()).max(1) as f64;
    let slash = if n.is_dir { "/" } else { "" };
    let share = value(n) as f64 / total;
    NcduCols {
        marked: st.is_marked(n),
        value: if st.by_files {
            thousands(value(n))
        } else {
            human(value(n))
        },
        share,
        name: format!("{}{slash}", n.name.to_string_lossy()),
    }
}

/// Dir Size info popup text; `modified` only when known without a network round trip.
pub fn ncdu_info(path: &Path, n: &Node, modified: Option<SystemTime>) -> String {
    let (kind, dirs) = if n.is_dir {
        (
            "directory",
            format!("\nDirectories: {}", thousands(ncdu::dirs(n))),
        )
    } else {
        ("file", String::new())
    };
    let date = modified
        .and_then(|t| jiff::ZonedDateTime::try_from(t).ok())
        .map_or_else(String::new, |z| {
            format!("\nModified:    {}", z.strftime("%Y-%m-%d %H:%M"))
        });
    format!(
        "Path:        {}\nType:        {kind}\nSize:        {} ({} bytes)\nFiles:       {}{dirs}{date}",
        path.display(),
        human(n.size),
        thousands(n.size),
        thousands(n.files)
    )
}

/// Dir Size treemap tooltip: path below the browsed directory, size, files of a directory.
pub fn ncdu_tip(rel: &Path, n: &Node) -> String {
    let size = format!("Size:  {}", human(n.size));
    if n.is_dir {
        format!("{}/\n{size}\nFiles: {}", rel.display(), thousands(n.files))
    } else {
        format!("{}\n{size}", rel.display())
    }
}

/// Dir Size title: directory, sort and the scan filter.
pub fn ncdu_title(st: &Ncdu) -> String {
    let key = if st.by_files { "count" } else { "size" };
    format!(
        "{} [{key}]{}",
        st.path().display(),
        scan_filter_tag(&st.scan_filter)
    )
}

/// Active scan filter for the title, so filtered sizes are not taken for full ones.
fn scan_filter_tag(f: &ncdu::Filter) -> String {
    let mut parts = Vec::new();
    if !f.include.is_empty() {
        parts.push(format!("include {}", f.include));
    }
    if !f.exclude.is_empty() {
        parts.push(format!("exclude {}", f.exclude));
    }
    if f.gitignore {
        parts.push("no gitignored".to_owned());
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("  🔍 filtered: {}", parts.join(", "))
    }
}

/// What the scan filter popup's fields take.
pub const NCDU_FILTER_INFO: &str = "Masks: * any run, ? one character, a name without them \
     matches exactly; comma separated; empty = all. Include: files only, e.g. *.log,*.mp4. \
     Exclude: files and dirs (not entered), e.g. .git,node_modules,.venv. Enter rescans.";

/// Dir Size footer: scan progress, else totals and keys.
/// Scan progress shown centered while Dir Size reads the tree.
pub fn ncdu_progress(st: &Ncdu) -> Option<String> {
    st.scanning().then(|| {
        format!(
            "{} files\n{} / {} dirs\n\n[Esc] Cancel",
            thousands(st.progress.files.load(Ordering::Relaxed)),
            thousands(st.progress.dirs_done.load(Ordering::Relaxed)),
            thousands(st.progress.dirs.load(Ordering::Relaxed))
        )
    })
}

pub fn ncdu_footer(st: &Ncdu) -> String {
    if st.scanning() {
        return "scanning...  [Esc] Cancel".to_owned();
    }
    let dir = st.current();
    format!("{}, {} files", human(dir.size), thousands(dir.files))
}
