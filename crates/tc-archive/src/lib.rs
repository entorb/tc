//! Archive browsing, extraction, packing and age encryption for tc: no UI dependencies.

use std::io;
use std::path::PathBuf;

pub mod archive;
#[doc(hidden)]
pub mod ops;

pub use archive::{
    AgeIdentities, Archive, Codec, Entry, Format, OFFICE_ZIP_EXTS, PackOptions, TempDir,
    is_office_zip, pack, validate_pub_file,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("archive: {0}")]
    Archive(String),
    #[error("archive is password-protected")]
    PasswordRequired,
    #[error("wrong archive password")]
    BadPassword,
    #[error("cancelled")]
    Cancelled,
}

pub type Result<T> = std::result::Result<T, Error>;

/// Attach the path to an io error.
pub(crate) fn io_err(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Error {
    let path = path.into();
    move |source| Error::Io { path, source }
}
