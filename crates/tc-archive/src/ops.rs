//! Local file helpers shared by archive reading, extraction and packing.

use std::fs;
use std::io;
use std::path::Path;

/// Socket, FIFO or device: opening one fails or blocks forever, its content is not a file.
pub fn is_special(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        let t = meta.file_type();
        t.is_socket() || t.is_fifo() || t.is_block_device() || t.is_char_device()
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        false
    }
}

/// Open a file for reading; sockets, pipes and devices are refused (opening a FIFO blocks forever).
pub fn open_regular(path: &Path) -> io::Result<fs::File> {
    if fs::metadata(path).is_ok_and(|m| is_special(&m)) {
        let msg = "socket, pipe or device: no file content to read";
        return Err(io::Error::new(io::ErrorKind::InvalidInput, msg));
    }
    fs::File::open(path)
}
