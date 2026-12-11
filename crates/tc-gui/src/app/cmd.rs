//! Command line: history, run in the main loop, reload after.

use super::{App, Mode, Ncdu, edit_key};
use crate::{KeyCode, KeyEvent, KeyModifiers};
use std::path::PathBuf;
use tc_core::cmdline::{self, LineEdit};

impl App {
    pub(super) fn cmd_key(&mut self, mut l: LineEdit, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => return,
            KeyCode::Enter => return self.run_cmd(&l.text),
            KeyCode::Up => l.prev(&self.history),
            KeyCode::Down => l.next(&self.history),
            // Dir Size has its own directory: the panel terminal would open elsewhere
            KeyCode::Char('o')
                if key.modifiers.contains(KeyModifiers::CONTROL) && self.ncdu.is_none() =>
            {
                self.mode = Mode::Cmd(l);
                return self.start_terminal();
            }
            _ => {
                edit_key(&mut l, key);
            }
        }
        self.mode = Mode::Cmd(l);
    }

    /// Remember the command and hand it to the main loop; empty does nothing.
    fn run_cmd(&mut self, text: &str) {
        let cmd = text.trim();
        if cmd.is_empty() {
            return;
        }
        if self.ncdu.is_none() && self.panels[self.active].archive().is_some() {
            self.mode = Mode::Message("No commands inside an archive.".into());
            return;
        }
        cmdline::push_history(&mut self.history, cmd);
        if let Some(file) = &self.history_file
            && let Err(e) = cmdline::save_history(file, &self.history)
        {
            self.mode = Mode::error(e.to_string());
        }
        let remote = match &self.ncdu {
            Some(st) => st.remote.as_ref(),
            None => self.panels[self.active].remote(),
        };
        self.run = Some((
            cmd.to_owned(),
            self.cmd_dir(),
            remote.map(|r| r.url().to_owned()),
        ));
    }

    /// Where the command line runs: the browsed Dir Size directory, else the active panel.
    pub fn cmd_dir(&self) -> PathBuf {
        self.ncdu
            .as_ref()
            .map_or_else(|| self.panels[self.active].path().to_owned(), Ncdu::path)
    }

    /// After a command ran: files may have changed in both panels.
    pub fn reload_all(&mut self) {
        self.free = Default::default();
        for p in &mut self.panels {
            if let Err(e) = p.reload() {
                self.mode = Mode::error(e.to_string());
            }
        }
    }
}
