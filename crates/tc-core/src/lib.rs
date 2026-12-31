//! Core of tc: panel model and file operations, no UI dependency.

use std::io;
use std::path::PathBuf;

pub use tc_archive as archive;
pub mod cmdline;
pub mod eta;
pub mod find;
pub mod hostclip;
pub mod hotlist;
pub mod ncdu;
pub mod ops;
pub mod panel;
pub mod popular;
pub mod props;
pub mod rename;
pub mod search;
pub mod settings;
pub mod sync;
pub mod top;
pub mod vfs;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("{}: is the same file", .0.display())]
    Exists(PathBuf),
    #[error("{}: file and directory cannot replace each other", .0.display())]
    TypeMismatch(PathBuf),
    #[error("{}: socket, pipe or device: its content cannot be copied", .0.display())]
    Special(PathBuf),
    #[error("{}: cannot copy or move a directory into itself", .0.display())]
    IntoItself(PathBuf),
    #[error("invalid name: {0}")]
    InvalidName(String),
    #[error("not enough free memory to edit (need {}, free {})", human(*need), human(*free))]
    OutOfMemory { need: u64, free: u64 },
    #[error("not a text file")]
    Binary,
    #[error("invalid pattern: {0}")]
    Pattern(String),
    #[error("archive: {0}")]
    Archive(String),
    #[error("archive is password-protected")]
    PasswordRequired,
    #[error("wrong archive password")]
    BadPassword,
    #[error("{0}")]
    Remote(String),
    #[error("{0}")]
    Process(String),
    #[error("cancelled")]
    Cancelled,
    #[error("text not representable in {0}, convert to UTF-8")]
    Unrepresentable(&'static str),
}

impl From<tc_archive::Error> for Error {
    fn from(e: tc_archive::Error) -> Self {
        match e {
            tc_archive::Error::Io { path, source } => Self::Io { path, source },
            tc_archive::Error::Archive(msg) => Self::Archive(msg),
            tc_archive::Error::PasswordRequired => Self::PasswordRequired,
            tc_archive::Error::BadPassword => Self::BadPassword,
            tc_archive::Error::Cancelled => Self::Cancelled,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Attach the path to an io error.
pub fn io_err(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Error {
    let path = path.into();
    move |source| Error::Io { path, source }
}

/// Human-readable byte size (`512 B`, `2.0 K`).
pub fn human(n: u64) -> String {
    const UNITS: [&str; 4] = ["B", "K", "M", "G"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        return format!("{n} B");
    }
    format!("{v:.1} {}", UNITS[i])
}
