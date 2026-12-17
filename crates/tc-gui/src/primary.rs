//! Linux primary selection: mouse-selected text, pasted with a middle click. No-op elsewhere.

#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    use arboard::{Clipboard, GetExtLinux, LinuxClipboardKind, SetExtLinux};
    use std::sync::Mutex;

    // X11 serves a selection only while its owner lives: keep one clipboard for the whole run
    static CLIP: Mutex<Option<Clipboard>> = Mutex::new(None);

    fn with<T>(f: impl FnOnce(&mut Clipboard) -> Option<T>) -> Option<T> {
        let mut guard = CLIP.lock().ok()?;
        if guard.is_none() {
            *guard = Clipboard::new().ok();
        }
        f(guard.as_mut()?)
    }

    pub fn set(text: Option<String>) {
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            with(|c| {
                c.set()
                    .clipboard(LinuxClipboardKind::Primary)
                    .text(text)
                    .ok()
            });
        }
    }

    pub fn get() -> Option<String> {
        with(|c| c.get().clipboard(LinuxClipboardKind::Primary).text().ok())
    }
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
mod imp {
    pub fn set(_text: Option<String>) {}

    pub fn get() -> Option<String> {
        None
    }
}

pub use imp::{get, set};
