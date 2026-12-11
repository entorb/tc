//! Error popups also go to Sentry (client set up in `crash.rs`; without one, e.g. in tests,
//! nothing is sent), with the code location and file names and servers masked.

use std::collections::HashSet;
use std::panic::Location;
use std::sync::{LazyLock, Mutex, PoisonError};

use tc_core::panel::Panel;

use super::Mode;
use crate::{KeyCode, KeyEvent, KeyModifiers};

/// Distinct reports per run: a failing loop must not eat the Sentry quota.
const MAX_REPORTS: usize = 50;

static SENT: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

impl Mode {
    /// The error popup, reported. Popups that only inform use [`Mode::Message`].
    #[track_caller]
    pub fn error(text: String) -> Self {
        report(&text);
        Self::Message(text)
    }
}

/// Send `text`, masked, once per run and code location.
#[track_caller]
pub fn report(text: &str) {
    let at = Location::caller();
    let message = format!("{}:{}: {}", at.file(), at.line(), mask(text));
    let mut sent = SENT.lock().unwrap_or_else(PoisonError::into_inner);
    if sent.len() < MAX_REPORTS && sent.insert(message.clone()) {
        sentry::capture_message(&message, sentry::Level::Error);
    }
}

/// [`report`] for an error text that is kept, e.g. in the editor's popup.
#[track_caller]
pub(super) fn reported(text: String) -> String {
    report(&text);
    text
}

/// Trail sent along with the next report or panic: command keys and what both panels show.
/// Never typed text (passwords): no plain characters, nor Ctrl+Alt (AltGr types with it).
pub(super) fn breadcrumb(key: KeyEvent, panels: &[Panel], active: usize) {
    let command = match key.code {
        KeyCode::F(_) | KeyCode::Enter | KeyCode::Esc | KeyCode::Delete => true,
        KeyCode::Char(_) => {
            key.modifiers.contains(KeyModifiers::CONTROL)
                != key.modifiers.contains(KeyModifiers::ALT)
        }
        _ => false,
    };
    if !command {
        return;
    }
    let kind = |p: &Panel| match () {
        () if p.remote().is_some() => "remote",
        () if p.archive().is_some() => "archive",
        () if p.is_virtual() => "list",
        () => "local",
    };
    let held: String = [
        (KeyModifiers::CONTROL, "Ctrl+"),
        (KeyModifiers::ALT, "Alt+"),
        (KeyModifiers::SHIFT, "Shift+"),
    ]
    .iter()
    .filter(|(m, _)| key.modifiers.contains(*m))
    .map(|(_, name)| *name)
    .collect();
    let message = format!(
        "{held}{:?}: {} panel, other {}",
        key.code,
        kind(&panels[active]),
        kind(&panels[1 - active]),
    );
    sentry::add_breadcrumb(sentry::Breadcrumb {
        message: Some(message),
        ..Default::default()
    });
}

/// Replaces quoted text, and in each `: ` separated part whatever looks like a path, URL,
/// `user@host`, file name or address.
// shortcut: pattern based, a bare name without a dot or a login in free server text gets
// through; send error kinds instead of texts if that shows up
fn mask(text: &str) -> String {
    let lines: Vec<_> = text.lines().map(mask_line).collect();
    lines.join("\n")
}

/// A path may hold `: ` itself: everything from its part on is masked, but an OS error tail.
fn mask_line(line: &str) -> String {
    let quoted = mask_quoted(line);
    let parts: Vec<&str> = quoted.split(": ").collect();
    let end = parts
        .iter()
        .position(|p| p.contains(['/', '\\', '@']))
        .map_or(parts.len(), |i| i + 1);
    let mut out: Vec<String> = parts[..end].iter().map(|p| mask_part(p)).collect();
    if let Some(tail) = parts[end..].last().filter(|t| is_os_error(t)) {
        out.push(mask_part(tail));
    }
    out.join(": ")
}

/// `io::Error` text: "Permission denied (os error 13)".
fn is_os_error(part: &str) -> bool {
    part.ends_with(')') && part.contains("(os error ")
}

/// `"…"` and `` `…` ``, also `'…'` where the quote starts a word (not `can't`).
fn mask_quoted(line: &str) -> String {
    let mut out = String::new();
    let mut close = None;
    let mut prev = ' ';
    for c in line.chars() {
        if let Some(q) = close {
            if c == q {
                close = None;
                out.push(c);
            }
        } else {
            out.push(c);
            if c == '"' || c == '`' || (c == '\'' && !prev.is_alphanumeric()) {
                close = Some(c);
                out.push('…');
            }
        }
        prev = c;
    }
    out
}

/// Paths and file names may hold spaces: a path is masked from its first word to the end of the
/// part, a file name from the start of the part to its last dotted word.
fn mask_part(part: &str) -> String {
    let words: Vec<&str> = part.split(' ').collect();
    if let Some(i) = words.iter().position(|w| w.contains(['/', '\\', '@'])) {
        return [&words[..i], &["<path>"]].concat().join(" ");
    }
    match words.iter().rposition(|w| is_dotted(w)) {
        Some(i) => [&["<name>"], &words[i + 1..]].concat().join(" "),
        None => part.to_owned(),
    }
}

/// A dot between two letters or digits: file name, host name or address.
fn is_dotted(word: &str) -> bool {
    let c: Vec<char> = word.chars().collect();
    c.windows(3)
        .any(|w| w[1] == '.' && w[0].is_alphanumeric() && w[2].is_alphanumeric())
}

#[cfg(test)]
mod tests {
    use tc_core::panel::Panel;

    use super::{breadcrumb, mask};
    use crate::{KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn breadcrumbs_hold_command_keys_only() {
        let tmp = tempfile::tempdir().unwrap();
        let panels = [(); 2].map(|()| Panel::open(tmp.path()).unwrap());
        let altgr = KeyModifiers::CONTROL | KeyModifiers::ALT;
        let events = sentry::test::with_captured_events(|| {
            for (code, mods) in [
                (KeyCode::Char('s'), KeyModifiers::NONE),
                (KeyCode::Char('@'), altgr),
                (KeyCode::Char('b'), KeyModifiers::CONTROL),
            ] {
                breadcrumb(KeyEvent::new(code, mods), &panels, 0);
            }
            sentry::capture_message("x", sentry::Level::Error);
        });
        let trail = &events[0].breadcrumbs.values;
        assert_eq!(trail.len(), 1);
        let message = trail[0].message.as_deref().unwrap_or_default();
        assert!(message.contains("'b'"), "{message}");
        assert!(message.ends_with("local panel, other local"), "{message}");
    }

    #[test]
    fn masks_paths_names_and_servers() {
        for (text, want) in [
            (
                "/home/al/My Secret.txt: Permission denied (os error 13)",
                "<path>: Permission denied (os error 13)",
            ),
            (r"C:\Users\al\x y: denied", "<path>"),
            ("sftp://al@box/srv: timed out", "<path>"),
            ("/tmp/Deal: Acquisition", "<path>"),
            (
                "/tmp/Deal: Acquisition: Permission denied (os error 13)",
                "<path>: Permission denied (os error 13)",
            ),
            (
                r"C:\Users\al\Deal: Acquisition\a: Access is denied. (os error 5)",
                "<path>: Access is denied. (os error 5)",
            ),
            (r"C:\Users\al\Deal: Acquisition", "<path>"),
            ("connect al@box refused", "connect <path>"),
            ("Tax 2025.pdf: gone", "<name>: gone"),
            ("no route to 10.0.0.7 today", "<name> today"),
            (
                "name \"secret\" and 'x y' taken",
                "name \"…\" and '…' taken",
            ),
            ("can't read\n/a: no", "can't read\n<path>"),
            ("worker thread failed.", "worker thread failed."),
        ] {
            assert_eq!(mask(text), want, "{text}");
        }
    }
}
