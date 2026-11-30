//! Total Commander keys of the panels that map onto existing actions, plus their small helpers.

use super::App;
use crate::{KeyCode, KeyEvent, KeyModifiers};

impl App {
    /// A Total Commander key of the main panels; false when `key` is none of them.
    pub(super) fn tc_key(&mut self, key: KeyEvent) -> bool {
        let m = key.modifiers;
        let only = |want: KeyModifiers| m == want;
        match key.code {
            KeyCode::F(5) if only(KeyModifiers::ALT) => self.pack_open(),
            KeyCode::F(6) if only(KeyModifiers::ALT) => self.unpack_open(),
            KeyCode::F(6) if only(KeyModifiers::ALT | KeyModifiers::SHIFT) => self.unpack_here(),
            _ => return false,
        }
        true
    }
}
