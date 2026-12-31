//! Remote sessions: connect (Ctrl+N list, host key and password prompts), fetch for the editor, disconnect.

use super::{App, ConnForm, Done, Filter, Mode, VIEW_CAP, edit_key, list_nav, list_rows};
use crate::{KeyCode, KeyEvent, KeyModifiers};
use std::mem;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use tc_core::cmdline::LineEdit;
use tc_core::vfs::{self, Remote, Side};
use tc_core::{Error, hotlist};
use tc_remote::{Prompt, Scheme};

impl App {
    /// Panels and tabs on a remote go back to their local directory; remembered remote
    /// clipboard, undo and sync state is dropped, so each session closes with its last user.
    pub(super) fn disconnect_all(&mut self) {
        let remote = |s: &Side| matches!(s, Side::Remote(_));
        let panels = self.panels.iter_mut().chain(self.tabs.iter_mut().flatten());
        let errors: Vec<String> = panels
            .filter_map(|p| p.disconnect().err())
            .map(|e| e.to_string())
            .collect();
        self.file_clip.take_if(|c| remote(&c.side));
        self.rename_undo.take_if(|b| remote(&b.side));
        self.sync_again.take_if(|s| s.1.iter().any(remote));
        self.found.take_if(|f| f.remote);
        if !errors.is_empty() {
            self.mode = Mode::error(errors.join("\n"));
        }
    }
}

pub(super) enum CMsg {
    Ask(Prompt),
    Done(tc_core::Result<(Arc<dyn Remote>, String)>),
}

pub struct Connecting {
    pub url: String,
    /// Open question and the answer typed so far (a password, shown masked).
    pub ask: Option<(Prompt, LineEdit)>,
    pub(super) rx: Receiver<CMsg>,
    pub(super) reply: mpsc::Sender<Option<String>>,
}

impl App {
    pub(super) fn connections_save(&mut self) {
        if let Some(file) = &self.connections_file
            && let Err(e) = hotlist::save(file, &self.connections)
        {
            self.mode = Mode::error(e.to_string());
        }
    }

    pub(super) fn connections_key(&mut self, key: KeyEvent, sel: usize) {
        if key.code == KeyCode::Char('n') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return self.docker_containers();
        }
        let mut sel = sel.min(self.connections.len().saturating_sub(1));
        if list_nav(&mut self.list_filter, &self.connections, &mut sel, key) {
            self.mode = Mode::Connections(sel);
            return;
        }
        let shown = list_rows(&self.connections, &self.list_filter).contains(&sel);
        let url = self
            .connections
            .get(sel)
            .filter(|_| shown)
            .map(|u| u.to_string_lossy().into_owned());
        match (key.code, url) {
            (KeyCode::Esc | KeyCode::F(10) | KeyCode::Char('q'), _) => return,
            (KeyCode::Enter, Some(url)) => return self.connect(url),
            (KeyCode::Insert | KeyCode::Char('a'), _) => {
                self.list_filter = Filter::default();
                self.mode = Mode::ConnEdit(Box::new(ConnForm::new(None, "")));
                return;
            }
            (KeyCode::F(4) | KeyCode::Char('e'), Some(url)) => {
                self.list_filter = Filter::default();
                self.mode = Mode::ConnEdit(Box::new(ConnForm::new(Some(sel), &url)));
                return;
            }
            (KeyCode::Delete | KeyCode::Backspace, Some(_)) => {
                self.connections.remove(sel);
                self.connections_save();
                sel = list_rows(&self.connections, &self.list_filter)
                    .first()
                    .copied()
                    .unwrap_or(0);
                if matches!(self.mode, Mode::Message(_)) {
                    return;
                }
            }
            _ => {}
        }
        self.mode = Mode::Connections(sel);
    }

    /// Open the saved connections now; append running Docker / Podman containers when ready.
    pub(super) fn docker_containers(&mut self) {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut rows = Vec::new();
            for scheme in [Scheme::Docker, Scheme::Podman] {
                if let Ok(picks) = tc_remote::running(scheme) {
                    rows.extend(
                        picks
                            .into_iter()
                            .map(|p| PathBuf::from(format!("{}://{}", scheme.name(), p.host))),
                    );
                }
            }
            let _ = tx.send(rows);
        });
        self.container_job = Some(rx);
        self.mode = Mode::Connections(0);
    }

    pub(super) fn containers_tick(&mut self) {
        let Some(rx) = &self.container_job else {
            return;
        };
        let rows = match rx.try_recv() {
            Ok(rows) => rows,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Vec::new(),
        };
        self.container_job = None;
        for row in rows {
            if !self.connections.contains(&row) {
                self.connections.push(row);
            }
        }
    }

    /// Store an added or edited URL (no passwords: they are asked on connect).
    pub(super) fn conn_save(&mut self, row: Option<usize>, text: &str) {
        let text = text.trim();
        if let Err(e) = tc_remote::Url::parse(text) {
            self.mode = Mode::error(e.to_string());
            return;
        }
        let url = PathBuf::from(text);
        let sel = match row.filter(|&i| i < self.connections.len()) {
            Some(i) => {
                self.connections[i] = url;
                i
            }
            None => {
                self.connections.push(url);
                self.connections.len() - 1
            }
        };
        self.mode = Mode::Connections(sel);
        self.connections_save();
    }

    /// Connect in a worker; questions (host key, password) come back through `tick`.
    pub(super) fn connect(&mut self, url: String) {
        let (tx, rx) = mpsc::channel();
        let (reply, answers) = mpsc::channel::<Option<String>>();
        let u = url.clone();
        thread::spawn(move || {
            let mut ask = |p: Prompt| {
                tx.send(CMsg::Ask(p)).ok()?;
                answers.recv().ok().flatten()
            };
            let result = tc_remote::connect(&u, &mut ask);
            let _ = tx.send(CMsg::Done(result));
        });
        self.mode = Mode::Connecting(Connecting {
            url,
            ask: None,
            rx,
            reply,
        });
    }

    /// Host key: `y` trusts, `n`/Esc cancels; password: typed, Enter sends. Esc while waiting
    /// abandons the attempt (the worker finishes on its own).
    pub(super) fn connecting_key(&mut self, mut c: Connecting, key: KeyEvent) {
        let answer = match (&mut c.ask, key.code) {
            (None, KeyCode::Esc) => return,
            (Some(_), KeyCode::Esc) | (Some((Prompt::HostKey(_), _)), KeyCode::Char('n')) => {
                Some(None)
            }
            (Some((Prompt::HostKey(_), _)), KeyCode::Char('y')) => Some(Some("y".to_owned())),
            (Some((Prompt::Password(_), l)), KeyCode::Enter) => Some(Some(mem::take(&mut l.text))),
            (Some((Prompt::Password(_), l)), _) => {
                edit_key(l, key);
                None
            }
            _ => None,
        };
        if let Some(a) = answer {
            c.ask = None;
            let _ = c.reply.send(a);
        }
        self.mode = Mode::Connecting(c);
    }

    pub(super) fn connect_tick(&mut self) {
        let Mode::Connecting(c) = &mut self.mode else {
            return;
        };
        match c.rx.try_recv() {
            Ok(CMsg::Ask(p)) => {
                let mut l = LineEdit::default();
                l.secret = matches!(p, Prompt::Password(_));
                c.ask = Some((p, l));
            }
            Err(TryRecvError::Empty) => {}
            Ok(CMsg::Done(Ok((remote, dir)))) => {
                self.mode = Mode::Normal;
                if let Err(e) = self.panels[self.active].open_remote(remote, dir.into()) {
                    self.mode = Mode::error(e.to_string());
                }
            }
            Ok(CMsg::Done(Err(Error::Cancelled))) => self.mode = Mode::Normal,
            Ok(CMsg::Done(Err(e))) => self.mode = Mode::error(format!("{}: {e}", c.url)),
            Err(TryRecvError::Disconnected) => {
                self.mode = Mode::error("connect worker failed".into())
            }
        }
    }

    /// F3/F4 on a remote panel: download the file to a temp copy (worker), then view or edit it.
    pub(super) fn fetch_remote(&mut self, edit: bool) {
        let panel = &self.panels[self.active];
        let (Some(r), Some(e)) = (panel.remote().cloned(), panel.current()) else {
            return;
        };
        if e.is_dir {
            return;
        }
        let (r, path, size) = (r, panel.path().join(&e.name), e.size);
        self.fetch(r, path, size, edit);
    }

    pub(super) fn fetch(&mut self, r: Arc<dyn Remote>, path: PathBuf, size: u64, edit: bool) {
        if size > VIEW_CAP {
            self.mode = Mode::Message("File over 1 GiB: copy it with F5 instead.".into());
            return;
        }
        let title = PathBuf::from(format!("{}{}", r.url(), vfs::rpath(&path)));
        let total = size;
        self.spawn(
            "Downloading",
            title,
            total,
            false,
            move |progress, cancel| {
                let res = vfs::download_temp(&r, &path, VIEW_CAP, progress, cancel);
                if edit {
                    Done::Fetched(r, path, res)
                } else {
                    Done::Extracted(res)
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {

    use super::super::Mode;

    use crate::{KeyCode, KeyModifiers};

    use std::path::PathBuf;
    use std::sync::Arc;

    use super::super::tests::{key, settle, two_panels, type_keys, with};

    #[test]
    fn disconnect_all_closes_every_remote_hold() {
        let left = tempfile::tempdir().unwrap();
        let mem = tc_core::vfs::mem::Mem::new();
        let mut app = two_panels(left.path(), left.path());
        app.panels[1].open_remote(mem.clone(), "/".into()).unwrap();
        settle(&mut app);
        app.active = 1;
        with(&mut app, KeyCode::Char('t'), KeyModifiers::CONTROL); // tab on the same session
        settle(&mut app);
        assert!(Arc::strong_count(&mem) > 2);
        with(
            &mut app,
            KeyCode::Char('F'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        );
        settle(&mut app);
        assert_eq!(Arc::strong_count(&mem), 1);
        assert_eq!(app.panels[1].path(), left.path());
        assert!(app.panels[1].remote().is_none());
    }

    #[test]
    fn connection_list_add_edit_delete() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = two_panels(dir.path(), dir.path());
        // a Docker container as Ctrl+N autodetects it (94b8076), seeded instead of running
        // `docker ps`: the test must not depend on a Docker daemon with containers
        app.connections.push(PathBuf::from("docker://web"));
        app.mode = Mode::Connections(0);
        // new: focus on Host, Down to User
        key(&mut app, KeyCode::Insert);
        type_keys(&mut app, "h");
        key(&mut app, KeyCode::Down);
        type_keys(&mut app, "me");
        key(&mut app, KeyCode::Enter);
        // the Docker container is at index 0; rest of test operates on index 1 (SFTP)
        key(&mut app, KeyCode::F(4));
        type_keys(&mut app, "ost");
        key(&mut app, KeyCode::Enter);
        // connections[0] = docker, connections[1] = sftp
        assert_eq!(app.connections[1], PathBuf::from("sftp://me@host"));
        // Kubernetes: Space on Type cycles to it, Port is skipped
        key(&mut app, KeyCode::Insert);
        key(&mut app, KeyCode::Up);
        for _ in 0..3 {
            key(&mut app, KeyCode::Char(' '));
        }
        key(&mut app, KeyCode::Down);
        type_keys(&mut app, "web");
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Down);
        type_keys(&mut app, "srv");
        key(&mut app, KeyCode::Enter);
        // connections[0] = docker, connections[1] = kube test, connections[2] = sftp
        assert_eq!(app.connections[2], PathBuf::from("kube://default/web/srv"));
        // a whole URL in Host, spread over the fields when leaving it
        key(&mut app, KeyCode::Insert);
        type_keys(&mut app, "ftp://x@y:2121/d");
        key(&mut app, KeyCode::Tab);
        let Mode::ConnEdit(f) = &app.mode else {
            panic!()
        };
        assert_eq!(f.scheme(), tc_remote::Scheme::Ftp);
        key(&mut app, KeyCode::Enter);
        // connections: [docker, sftp, kube-test, ftp]
        assert_eq!(app.connections[3], PathBuf::from("ftp://x@y:2121/d"));
        // empty host: error, stays in the form
        key(&mut app, KeyCode::Insert);
        key(&mut app, KeyCode::Enter);
        assert!(matches!(&app.mode, Mode::ConnEdit(f) if f.error.is_some()));
        assert_eq!(app.connections.len(), 4);
        key(&mut app, KeyCode::Esc);
        assert!(matches!(app.mode, Mode::Connections(_)));
        for _ in 0..4 {
            key(&mut app, KeyCode::Delete);
        }
        assert!(app.connections.is_empty());
        key(&mut app, KeyCode::Esc);
        assert!(matches!(app.mode, Mode::Normal));
    }

    #[test]
    fn password_prompt_secret_set_line_ignored_and_keys_paste_reply() {
        use super::{CMsg, Connecting};
        use std::sync::mpsc;
        use tc_remote::Prompt;

        let dir = tempfile::tempdir().unwrap();
        let mut app = two_panels(dir.path(), dir.path());
        settle(&mut app);
        let (tx, rx) = mpsc::channel();
        let (reply_tx, reply_rx) = mpsc::channel();
        app.mode = Mode::Connecting(Connecting {
            url: "sftp://h".into(),
            ask: None,
            rx,
            reply: reply_tx,
        });
        tx.send(CMsg::Ask(Prompt::Password("Password:".into())))
            .unwrap();
        app.tick();
        let _keep_tx = tx;

        type_keys(&mut app, "s3cr3t");
        let Mode::Connecting(c) = &app.mode else {
            panic!("expected Mode::Connecting");
        };
        let l = &c.ask.as_ref().unwrap().1;
        assert!(l.secret, "connect password LineEdit must be secret");
        assert_eq!(l.text, "s3cr3t");

        // widget echo (stars) never overwrites the real password; caret still moves
        app.set_line("******".into(), 2);
        key(&mut app, KeyCode::Char('X'));
        app.on_paste("QQ".into());
        key(&mut app, KeyCode::Left);
        app.tick();

        let Mode::Connecting(c) = &app.mode else {
            panic!("expected Mode::Connecting");
        };
        let l = &c.ask.as_ref().unwrap().1;
        let expected = l.text.clone();
        assert_eq!(expected, "s3XQQcr3t");
        assert_eq!(l.cur, 4, "Left caret move undone");

        key(&mut app, KeyCode::Enter);
        assert_eq!(reply_rx.try_recv().unwrap(), Some(expected));
    }

    #[test]
    fn container_discovery_merges_without_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = two_panels(dir.path(), dir.path());
        app.connections = vec![PathBuf::from("sftp://host"), PathBuf::from("docker://web")];
        app.mode = Mode::Connections(1);
        let (tx, rx) = std::sync::mpsc::channel();
        app.container_job = Some(rx);
        tx.send(vec![
            PathBuf::from("docker://web"),
            PathBuf::from("podman://box"),
        ])
        .unwrap();
        app.containers_tick();
        assert_eq!(
            app.connections,
            [
                PathBuf::from("sftp://host"),
                PathBuf::from("docker://web"),
                PathBuf::from("podman://box"),
            ]
        );
        assert!(app.container_job.is_none());
        assert!(matches!(app.mode, Mode::Connections(1)));
    }
}
