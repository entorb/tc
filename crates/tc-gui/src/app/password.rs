//! Password prompt for encrypted `.zip` / `.rar` / `.7z` archives (open in panel, unpack, mixed
//! `.age` + password batches). Passwords live only in memory, never in settings or errors.

use super::widgets::{edit_key, masked_view, step_focus};
use super::{AgeKeyPurpose, App, Done, Mode, Op};
use crate::{KeyCode, KeyEvent};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tc_core::Error;
use tc_core::archive::{AgeIdentities, Archive, Format};
use tc_core::cmdline::LineEdit;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PasswordPurpose {
    Open { side: usize },
    UnpackHere,
    UnpackTo,
}

#[derive(Clone)]
pub struct PasswordForm {
    pub password: LineEdit,
    pub folder: LineEdit,
    pub focus: usize,
    pub error: Option<String>,
    pub(super) purpose: PasswordPurpose,
    pub(super) targets: Vec<PathBuf>,
    pub(super) encrypted: Vec<PathBuf>,
    pub(super) age_ids: Option<Arc<AgeIdentities>>,
    /// Exact folder path while `folder.text` equals `folder_display` (may be non-UTF-8).
    folder_path: PathBuf,
    folder_display: String,
}

impl PasswordForm {
    pub fn has_folder(&self) -> bool {
        self.purpose == PasswordPurpose::UnpackTo
    }

    pub fn is_open(&self) -> bool {
        matches!(self.purpose, PasswordPurpose::Open { .. })
    }

    pub fn subtitle(&self) -> String {
        let n = self.targets.len();
        match self.purpose {
            PasswordPurpose::Open { .. } => {
                "Opens a password-protected archive in a read-only panel".into()
            }
            PasswordPurpose::UnpackTo => {
                format!("Unpack {n} archive(s) into Folder (password for protected ones)")
            }
            PasswordPurpose::UnpackHere => {
                format!("Unpack {n} archive(s) into new folders beside them")
            }
        }
    }

    pub fn ok_label(&self) -> &'static str {
        if self.is_open() { "Open" } else { "Unpack" }
    }

    pub fn line_mut(&mut self) -> Option<&mut LineEdit> {
        match self.focus {
            0 => {
                self.password.secret = true;
                Some(&mut self.password)
            }
            1 if self.has_folder() => Some(&mut self.folder),
            _ => None,
        }
    }

    /// Stars-only copy for `draw`: real text and caret never go into the widget, `secret` on.
    pub fn password_view(&self) -> LineEdit {
        masked_view(&self.password)
    }

    pub(super) fn folder_source(&self) -> PathBuf {
        if self.folder.text == self.folder_display {
            self.folder_path.clone()
        } else {
            PathBuf::from(&self.folder.text)
        }
    }

    fn row_count(&self) -> usize {
        if self.has_folder() { 2 } else { 1 }
    }
}

/// What a mouse did in the password prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordClick {
    Focus(usize),
}

pub(super) struct PasswordProbeOut {
    pub purpose: PasswordPurpose,
    pub targets: Vec<PathBuf>,
    pub age_ids: Option<Arc<AgeIdentities>>,
    /// Folder path already confirmed by the age prompt (`None` when not asked yet).
    pub folder: Option<PathBuf>,
    pub result: tc_core::Result<Vec<PathBuf>>,
}

pub(super) struct PasswordCheckOut {
    pub form: Box<PasswordForm>,
    pub result: tc_core::Result<()>,
}

pub(super) fn is_pw_path(p: &Path) -> bool {
    matches!(
        Format::detect(p),
        Some(Format::Zip | Format::Rar | Format::SevenZ)
    )
}

fn probe_needed(files: &[PathBuf], cancel: &AtomicBool) -> tc_core::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for f in files {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        if Archive::needs_password(f, cancel)? {
            out.push(f.clone());
        }
    }
    Ok(out)
}

fn check_passwords(files: &[PathBuf], password: &[u8], cancel: &AtomicBool) -> tc_core::Result<()> {
    for f in files {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        Archive::verify_password(f, password, cancel)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn unpack_batch(
    targets: &[PathBuf],
    dest: Option<&Path>,
    ids: Option<&Arc<AgeIdentities>>,
    password: Option<&[u8]>,
    pw_files: &[PathBuf],
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> tc_core::Result<()> {
    for f in targets {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let dir = match dest {
            Some(d) => d.to_owned(),
            None => {
                let stem = Format::stem(f).filter(|s| !s.is_empty());
                f.with_file_name(stem.unwrap_or_else(|| "unpacked".into()))
            }
        };
        let pw = if pw_files.contains(f) {
            password.map(<[u8]>::to_vec)
        } else {
            None
        };
        let arch = Archive::open_with_keys(f, ids.cloned(), pw, &AtomicU64::new(0), cancel)?;
        arch.unpack(&dir, progress, cancel)?;
    }
    Ok(())
}

impl App {
    pub(super) fn unpack_purpose(purpose: AgeKeyPurpose) -> Option<PasswordPurpose> {
        match purpose {
            AgeKeyPurpose::Open { .. } => None,
            AgeKeyPurpose::UnpackHere => Some(PasswordPurpose::UnpackHere),
            AgeKeyPurpose::UnpackTo => Some(PasswordPurpose::UnpackTo),
        }
    }

    /// Probe `.zip` / `.rar` / `.7z` targets in a worker (`needs_password`), then open prompt or run
    /// the flow directly when nothing in the batch is password-protected. `folder` carries
    /// a Folder value already confirmed by the age prompt.
    pub(super) fn probe_passwords(
        &mut self,
        purpose: PasswordPurpose,
        targets: Vec<PathBuf>,
        age_ids: Option<Arc<AgeIdentities>>,
        folder: Option<PathBuf>,
    ) {
        let probe_files: Vec<PathBuf> = targets.iter().filter(|f| is_pw_path(f)).cloned().collect();
        let path = targets.first().cloned().unwrap_or_default();
        self.spawn("Checking", path, u64::MAX, false, move |_, cancel| {
            Done::PasswordProbed(PasswordProbeOut {
                purpose,
                targets,
                age_ids,
                folder,
                result: probe_needed(&probe_files, cancel),
            })
        });
    }

    pub(super) fn password_probed(&mut self, out: PasswordProbeOut, cancelled: bool, path: &Path) {
        if cancelled || matches!(out.result, Err(Error::Cancelled)) {
            return;
        }
        let encrypted = match out.result {
            Ok(encrypted) => encrypted,
            Err(e) => {
                self.mode = Mode::error(format!("{}: {e}", path.display()));
                return;
            }
        };
        if encrypted.is_empty() {
            self.no_password_needed(out.purpose, out.targets, out.age_ids, out.folder);
            return;
        }
        let folder_path = out.folder.unwrap_or_else(|| self.pack_dir());
        let folder_display = folder_path.to_string_lossy().into_owned();
        let mut password = LineEdit::default();
        password.secret = true;
        self.mode = Mode::Password(Box::new(PasswordForm {
            password,
            folder: LineEdit::from(folder_display.clone()),
            folder_path,
            folder_display,
            focus: 0,
            error: None,
            purpose: out.purpose,
            targets: out.targets,
            encrypted,
            age_ids: out.age_ids,
        }));
    }

    fn no_password_needed(
        &mut self,
        purpose: PasswordPurpose,
        targets: Vec<PathBuf>,
        age_ids: Option<Arc<AgeIdentities>>,
        folder: Option<PathBuf>,
    ) {
        match purpose {
            PasswordPurpose::Open { side } => {
                if let Some(file) = targets.first().cloned() {
                    self.spawn_archive_keys(side, file, age_ids, None);
                }
            }
            PasswordPurpose::UnpackTo => {
                if let Some(path) = folder {
                    let dir = self.panels[self.active].path().join(path);
                    self.spawn_unpack_to(targets, Some(dir), age_ids, None, Vec::new());
                } else {
                    let text = self.pack_dir().to_string_lossy().into_owned();
                    self.mode = Mode::Transfer(Op::Unpack, targets, LineEdit::from(text));
                }
            }
            PasswordPurpose::UnpackHere => {
                self.spawn_unpack_to(targets, None, age_ids, None, Vec::new());
            }
        }
    }

    /// Shared unpack worker for plain, `.age` and password-protected archives (`dest`: `Some`
    /// dir for all, `None` for one `<stem>/` beside each archive; password only to `pw_files`).
    pub(super) fn spawn_unpack_to(
        &mut self,
        targets: Vec<PathBuf>,
        dest: Option<PathBuf>,
        ids: Option<Arc<AgeIdentities>>,
        password: Option<Vec<u8>>,
        pw_files: Vec<PathBuf>,
    ) {
        let path = dest
            .clone()
            .or_else(|| targets.first().map(|f| f.with_file_name("")));
        self.spawn(
            "Unpacking",
            path.unwrap_or_default(),
            u64::MAX,
            false,
            move |progress, cancel| {
                Done::Packed(unpack_batch(
                    &targets,
                    dest.as_deref(),
                    ids.as_ref(),
                    password.as_deref(),
                    &pw_files,
                    progress,
                    cancel,
                ))
            },
        );
    }

    pub(super) fn password_key(&mut self, key: KeyEvent, mut form: Box<PasswordForm>) {
        match key.code {
            KeyCode::Esc | KeyCode::F(10) => return,
            KeyCode::Enter | KeyCode::F(4) => return self.password_confirm(form),
            KeyCode::Tab | KeyCode::Down => {
                let n = form.row_count();
                form.focus = step_focus(0..n, form.focus, 1, |_| false);
                form.error = None;
            }
            KeyCode::BackTab | KeyCode::Up => {
                let n = form.row_count();
                form.focus = step_focus(0..n, form.focus, -1, |_| false);
                form.error = None;
            }
            _ => {
                if let Some(l) = form.line_mut() {
                    edit_key(l, key);
                }
                form.error = None;
            }
        }
        self.mode = Mode::Password(form);
    }

    fn password_confirm(&mut self, mut form: Box<PasswordForm>) {
        if form.has_folder() && form.folder.text.is_empty() {
            form.error = Some("Folder is empty".into());
            self.mode = Mode::Password(form);
            return;
        }
        form.error = None;
        let encrypted = form.encrypted.clone();
        let path = encrypted.first().cloned().unwrap_or_default();
        let password = form.password.text.as_bytes().to_vec();
        self.spawn("Checking", path, u64::MAX, false, move |_, cancel| {
            Done::PasswordChecked(PasswordCheckOut {
                form,
                result: check_passwords(&encrypted, &password, cancel),
            })
        });
    }

    pub(super) fn password_checked(&mut self, out: PasswordCheckOut, cancelled: bool) {
        let PasswordCheckOut { mut form, result } = out;
        if cancelled || matches!(result, Err(Error::Cancelled)) {
            self.mode = Mode::Password(form);
            return;
        }
        match result {
            Ok(()) => {
                // clear password from UI form state immediately on success
                let pw = std::mem::take(&mut form.password.text).into_bytes();
                self.password_ok(&mut form, pw);
            }
            Err(Error::BadPassword | Error::PasswordRequired) => {
                form.error = Some("Wrong password".into());
                self.mode = Mode::Password(form);
            }
            Err(e) => {
                form.error = Some(e.to_string());
                self.mode = Mode::Password(form);
            }
        }
    }

    fn password_ok(&mut self, form: &mut PasswordForm, password: Vec<u8>) {
        match form.purpose {
            PasswordPurpose::Open { side } => {
                if let Some(file) = form.targets.first().cloned() {
                    self.spawn_archive_keys(side, file, form.age_ids.clone(), Some(password));
                }
            }
            PasswordPurpose::UnpackHere | PasswordPurpose::UnpackTo => {
                let dest = if form.has_folder() {
                    Some(self.panels[self.active].path().join(form.folder_source()))
                } else {
                    None
                };
                self.spawn_unpack_to(
                    form.targets.clone(),
                    dest,
                    form.age_ids.clone(),
                    Some(password),
                    form.encrypted.clone(),
                );
            }
        }
    }

    pub fn password_click(&mut self, click: PasswordClick) {
        let mut mode = std::mem::replace(&mut self.mode, Mode::Normal);
        if let Mode::Password(form) = &mut mode
            && let PasswordClick::Focus(r) = click
            && r < form.row_count()
        {
            form.focus = r;
            form.error = None;
        }
        if matches!(self.mode, Mode::Normal) {
            self.mode = mode;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PasswordClick, PasswordForm, PasswordPurpose, is_pw_path};
    use crate::app::menu::{ModBar, PASSWORD_OPEN_FOOTER, PASSWORD_UNPACK_FOOTER};
    use crate::app::tests::{key, settle, two_panels, type_keys, type_text, wait, with};
    use crate::{KeyCode, KeyModifiers};
    use std::fs;
    use std::io::Write;
    use std::path::Path;
    use tc_core::archive::{self, PackOptions};

    const SEVENZ_ENCRYPTED: &str = r#"
377abcaf271c00045dec951b6d0a00000000000023000000000000006607184547e0c6649bf38f04c45e005f57947d3b
10a0c1a96c3920582024c5dd5649d06c67b5352cb7ac1e1861b2b540d678b57b330ee8071890098d250cbae626a69b95
f5f364480e09dfed9e5bd5190c895ecac0085d8620cf4c0732fe845da5c291fdb8c3bf0b842d9085744938f7b2e6a81f
9b87b443f2cab6e3444734fc033f790f18c53632a7a956fe10b8d067a475f7c76672085f77b5d1934dec24a5776b12bd
39c22791cc367bc955f88478f3a55cd3e72387dfc05b015bf317cd24d288f94189694e4cd6d8481c92352d5063c42bde
a989fb8c54091df423b95495a43d9b4bbdacb57d758e66f929877358e35a520beecff16498b733290289c9d892d723f1
200d7f42655fe2fb5501214bf23b89c140cc653c884b7fca3d818b8fd942cab8f0d88d319306efa115ab27704104f72d
a80daa5592cb52bda643d5f6832ffd30987f44ece35f79872b55e6b4596231d261d87ecf358de9dd9e69d1660ba707ed
0b6ce4f0b291dc911565456447fbf47cda6d727ad5b27b6919902b0efc00cdd02bdbb1460e5179311ce0e46a0406d2a8
d4f53a6615d4ab4dbfd9ab84c33406a269c5df783e2bcc3d92ba806e393d9616a59ddec247cd1554d91bbf1f12839707
5b9fd272d90aa2d00be87ec6cd8ea4edf1bd5050dd1d30e3d3f0f7044bbf9a1c5dec9b7b19236dab6b5a567a8cd070d4
ac18bdcec50a4f7c41d9cb330a9c2ed3542adbb7afe8da35d1f4a2d0eed0b0aa708e94e3b6915205b61e0292cb92ee20
bb09ee5b4cfcd9dfcdda745249674d05bfe133aee07563a6475fdf594fba9bc5f2d1bec5a0b757a27b73d57fc76abbb8
dddac3a9197f77a54c0d29bd372550aeb2e603063886bceedcd2470e7588a86f9e50239e012fdc0f1d9452742a0a4b19
98de87e3b3ffe8e94f077299cb29938be89cbc019cb84f455dd2a9b3c8f89d2eb58f9e0cfe444a6624187811a24eff7a
70377bcc1a566ab2379942e8532004c9b0cc652b209505232c1ea76a61027639acc7ba3485b42124cb12a3ca8e45496d
a4f3c0e75bf5071d33b8301f659a170b129d792b3be6b34fd16bf3ccec062ed889ae6f3760c86d152c3ff8a60768e352
b80a3e364ea19b5405f00399628dfb9303e94d805eee0c5e5093d83bb52f861895178a4cdf8796131ef76c6c834c3101
f9563cbc2b30db5fca7bcb777df6f80f05b37e112bd519e02fe4f6e9ad2a81b7a3fec4611d00b673e9cadf1606bc448b
4957afa8c1f8c9b64b3e222ee36e077a85cf1d6004dc4331191745e5ea1bf177362e64694334c212e497565f02c4b55d
a2341e6bd57d709868f0ab783102775b217633ee48e9da9749de8ddc0889c7133f03c86b54cdb29522376e6ee6a6ff38
2b93fa553de110204d91be6a329433a43000783412dd0b7d8686390cfc8398fb1762f13c19b0ceaa80ecc3bdccc029fa
b9e1ef13a2fc2a2d068a355ce0ef3228aafeec25c981293b16e2b37c541e4a852146e81a73d1cd14497963810a0c1fde
2a90d749f65c827829b7d04557e29d4c475eb5311d693d05a487eb8751c0e032d185443a2e8828ad60db68c1d72c3e96
0de65d5148f63a47b11799b1b1c8912e17e0ae0fc7ec273d07d26a66b3d5b5308f3fb69485a021700c12d829d8d419c9
11e57eeeb4a949d22f72b3597dde8dbe19fd0f6eaf9d962392f5f9e4d8129165c7925b2965607d3e48aba579e1c09732
52347aa8ffcd94f65199728aa96a77a277f978b54f86ee81518cf39d8a9781675cd09f202d8c78660d6b806d363295f3
16e82ac4f6534a1428734db44f74d4ed6789b1337a21ea0cc4c282a2b150a1691bb172b7a2197c2fa72d42a5fefcf9be
5ca16d277db5b7ebfb8f505efd8aaa79da7dcde56d1af799c9643f4d7a7ea9c3cacab82e38f768f1801537c66e9e5ee4
4825f2f2d12ec4450c6db452825cf1afaab6b2c4e623a624d9785fbf77b17fe7122b9a6008462c5e9244d4ebd4c4f3b3
7065be4b9414fe58e50c8ce055956d47995386e5c63936212219f02095d18e2c8076d1233d58cad2eb927c482669bc4f
174651e6714d089c2417b9a7fd95f4caed1504852f88c653bc8176c339f1a55d125235e5cefe720a58407cc5bd1b12ef
d83c9c0005ed72d529db896cc5759019a5dc5626370313664a38d0f702dd737ee7515e3ec5944541e7e9977d42ad460a
c2082e34574079315d2814fe3a8511139a56e226c8e870aeb50b69edc748e4c04bddd2f83286334dc2ff41e658c9aaf4
a293e66e64a4f0368a420e6c0aa0a20e547c8dfbc20481f5e0eb146c4a02d19d0c0590a62d52aee25b3fda782807b4de
7b93ae9c5f94d5f3e20e7a70b4ab958c975e2274a4c1d2483c81b5fbd8d33cc110751da1b62b982a993edde32c52e5b7
9f271ffa479cf82aaa36bff9d854a509f49b0ef5e31930966541ad738fd141e1aa69049a3c45950f8e99e327e0969fdf
051596668abf9c0febccf489ac372e97e936ccfbcd4409b4cdedeb1e7d79029240c887e92e3d4cfdeaa0dc9cc95bd47c
4f10ef40e7099233a573f93197939e10ca47ef710ab9338af8a11ac40bf23804e7084a8a37c726e719bc4f9aa2f4b07b
95b8e703da9197b1fac395a28eebff8977fda5dc6bfaba64e00f6f7c4207195ad05ba5bfbcc4b43a8b4fffda003c4e46
cd00eb21151fee18f04f366175781648aed2c1dfbcbedba8cf331cf72a08aeb9e0091af1c21f70c9bbc8efeda38bd1f6
20133b1995e9f508a763627cfdf4ed59f3858355ce32b13220b71379f668b4a13a5eba819370423c771c15dac3117b20
28adf2afa6372b967733403e5bbff14e3e1840c42b98c29e5e624eff3b775cd3c253bca65d45ed800f23c12476ce108d
0b0a3874e34fc2776aa306f99e92a50da4502706ca26fc710bae9530138992bcc789636f1b5a1462d4b37dcc44858d2c
bb713a8494fdd534c0c6d814ba6f647721010165dc34b85052a85c682b3078b2b88087a193b80acc08dbd348b7e2b855
8a2ab967c4c338dbd43ac65e2b2d7dcbccb1f94739df9e71aa502a93657f25da4e3fdc6edd93b780d622a274e997602d
c48f7ea815d7dc7d64614dac9d35ef6c5a8666d00033ff653764086a7795c3680412f8c5841b2a8591ca280fe8eadb6d
f9db57c0e2a1e711f3b376202adcc61e02e31399f38cb40945f3d0945a274f7469e9808ec99229cc39008b44122d8743
6cf7baa41b72837e2610eb6eca363aef5e2c1228d89ef9f86e88af9e7ff42fbb00cf66aa385cb82a52abe7d854c7f517
e6088f95260829592cf4ebb5d479bc8af4d438e1614de409c0e61117e4a595405a037f4e7fc466b7b58b816c0b8263d1
04bdd6369a4f8fa296d2b3b873a754aa003b8d391694b662c36021eca2a672016d64f3bb6b7817d9df746f8f21988055
2d3429599a943f386ad2cc30511053c8be1a13bd93f33e1434aafffaf666eedf1b866f8f3da1e9afab6cdda5771fbe34
20c278eb761380f867b1c8aa3370131d8c1fd86fad03d19c7a780ccef48fb2de0000813307ae0fd59417011724d1cfe4
0428052f1776818da04693cfdf5c74cab4a2067022d0760a91695f1fad1b6dd07720eae47e814899a7c54cfe2efb5020
278599a087b4ad36b7631885c4a4745b69f01124b87d4e90fa697fccc6950dbf3a55c39d7b9cc9340a47e92b0d6f01c0
d21567aa369c142051b5107a1b75d7736c5c305ee43e4fdef4cbb81cad3c46c117a85369ef4b0171c9a6da2678a1c35c
bdbc2d3d0ba74ebb08dc50d120170689c0010980ad00070b01000123030101055d001000000c80f20a011e1c24ba0000
"#;

    const SEVENZ_COPY: &str = r#"
377abcaf271c0004196afd2618000000000000005a00000000000000c07a289001001373696d706c6520636f70792065
6e636f64696e67000104060001091800070b01000221210100010001000c141400080a016483011a0000050119070000
000000000011130063006f00700079002e0074007800740000001900140a0100fbe8a96eeff5d8011506010020000000
0000
"#;

    const CAB_STORE: &str = r#"
4d534346000000000a010000000000002c0000000000000003010100030000006b090000780000000100000000000000
000000000000913d46a52000656d707479003c000000000000000000913d46a52000646972315c66696c6531004e0000
003c0000000000913d46a52000646972325c66696c65320083098d6c8a008a0020202020202020202020202020202020
2020202020202020202066696c65203120636f6e74656e74730a68656c6c6f0a68656c6c6f0a68656c6c6f0a20202020
2020202020202020202020202020202020202020202066696c65203220636f6e74656e74730a68656c6c6f0a68656c6c
6f0a68656c6c6f0a68656c6c6f0a68656c6c6f0a68656c6c6f0a
"#;

    const RAR4_DATA_ENC: &str = r#"
526172211a0700cf907300000d0000000000000021cb742494330020000000060000000304f729e23a6f695d1d330900
b481000066696c65312e747874cc3eb5eb462ece0300c0ff378c1a8032ef4499d568884719bc06ab6666eec698be4445
d75326394b3ab1c43d7b00400700
"#;

    const RAR4_HEADER_ENC: &str = r#"
526172211a0700ce997380000d00000000000000bc227d55720fb4fac59031db093e341dc66d79eda0cd45e17f0c7a80
f3dadd9a574fb467dd7bd1eab080f6723be5a17508a30d62de73413b3df31ceeb455d56589598dd3e983e6f963e75a1c
e21d873fe5a05015e4d1d2a71d2b47ba6e5f9628da694ff92bf23e38bc227d55720fb4faf24127f5d7e36ed4c07039a9
57df3ea5
"#;

    const RAR5_AES_ENC: &str = r#"
526172211a0701003392b5e50a01050600050101808000fd6e88477502035fb000009e00208003000968656c6c6f2e74
7874300100030f45bc8bc6ebb7ef26b0103227b4789cd309e9d1b8b00c5ba9ddb3ea2e73fbedb457085251037aaeaa65
4b3cef2202001f7c1e9ab2560a0492d3eb0860e7190c2f646a692dfa098d41dc64a0efd2df900a0302672e40e105d6dc
011a82cdb9aa8e7a7d343492315bd0a15dd11d0244c60bf495215dc6b54213f6f0c0023ef9bde00e69c6b9db783a83ed
ac1d77565103050400
"#;

    fn unhex(s: &str) -> Vec<u8> {
        let b: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
        (0..b.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(std::str::from_utf8(&b[i..i + 2]).unwrap(), 16).unwrap())
            .collect()
    }

    fn cursor_on(app: &mut crate::app::App, name: &str) {
        app.panels[app.active].reload().unwrap();
        settle(app);
        let row = app.panels[app.active]
            .entries()
            .iter()
            .position(|e| e.name == name)
            .unwrap_or_else(|| panic!("{name} not in panel entries"));
        app.panels[app.active].set_cursor(row);
    }

    fn pw_form(app: &crate::app::App) -> &PasswordForm {
        match &app.mode {
            crate::app::Mode::Password(f) => f,
            _ => panic!("expected Mode::Password, got another mode"),
        }
    }

    fn make_zip(path: &Path, inner: &str, data: &[u8]) {
        let f = fs::File::create(path).unwrap();
        let mut z = zip::ZipWriter::new(f);
        z.start_file(inner, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(data).unwrap();
        z.finish().unwrap();
    }

    fn password_form_never_in_error(f: &PasswordForm) {
        if let Some(e) = &f.error {
            assert!(!e.contains(&f.password.text), "error leaked password: {e}");
            assert!(f.password.text.is_empty() || !e.contains("***"));
        }
    }

    #[test]
    fn open_7z_prompts_on_wrong_password_reuses_on_f3_and_f5() {
        let left = tempfile::tempdir().unwrap();
        let right = tempfile::tempdir().unwrap();
        fs::write(left.path().join("enc.7z"), unhex(SEVENZ_ENCRYPTED)).unwrap();
        fs::write(left.path().join("plain.7z"), unhex(SEVENZ_COPY)).unwrap();
        make_zip(&left.path().join("app.jar"), "inside.txt", b"jar body");

        let mut app = two_panels(left.path(), right.path());
        cursor_on(&mut app, "enc.7z");
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        {
            let f = pw_form(&app);
            assert!(f.is_open() && !f.has_folder());
            assert_eq!(f.purpose, PasswordPurpose::Open { side: 0 });
            assert_eq!(app.footer_keys(), &PASSWORD_OPEN_FOOTER);
            assert!(app.footer_active() && app.takes_f1());
            assert!(f.line_mut_is_secret());
        }
        assert!(!app.panel_keys());
        assert!(app.footer_bar(ModBar::Alt).is_empty());

        // set_line with stars from widget cannot overwrite real password; Tab stays on Password
        key(&mut app, KeyCode::Tab);
        assert_eq!(pw_form(&app).focus, 0);
        app.set_line("***".into(), 2);
        assert!(pw_form(&app).password.text.is_empty());

        type_keys(&mut app, "bad-pw");
        assert_eq!(pw_form(&app).password_view().text, "******");
        assert_eq!(pw_form(&app).password_view().cur, 6);
        assert!(pw_form(&app).password_view().secret);
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        {
            let f = pw_form(&app);
            assert_eq!(f.error.as_deref(), Some("Wrong password"));
            assert_eq!(f.password.text, "bad-pw");
            password_form_never_in_error(f);
            assert!(app.panels[0].archive().is_none());
        }

        // Ctrl+U clears, paste supplies password, F4 (footer key) confirms
        with(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL);
        assert!(pw_form(&app).password.text.is_empty());
        app.on_paste("sevenz-rust\n".into());
        assert_eq!(pw_form(&app).password.text, "sevenz-rust");
        app.password_click(PasswordClick::Focus(9)); // out of range: ignored
        assert_eq!(pw_form(&app).focus, 0);
        key(&mut app, KeyCode::F(4));
        assert!(matches!(app.mode, crate::app::Mode::Work(_)));
        wait(&mut app);
        settle(&mut app);
        assert!(
            app.panels[0].archive().is_some(),
            "panel did not open after good password"
        );

        // F3 views an encrypted entry reusing the stored password (no second prompt)
        cursor_on_archive(&mut app, "encripted");
        key(&mut app, KeyCode::Enter);
        settle(&mut app);
        cursor_on_archive(&mut app, "7zFormat.txt");
        key(&mut app, KeyCode::F(3));
        wait(&mut app);
        assert!(
            matches!(app.mode, crate::app::Mode::View { .. }),
            "F3 failed to view entry"
        );
        key(&mut app, KeyCode::Esc);
        app.tick();
        assert!(matches!(app.mode, crate::app::Mode::Normal));

        // F5 copies entry out reusing the password (no second prompt)
        cursor_on_archive(&mut app, "7zFormat.txt");
        key(&mut app, KeyCode::F(5));
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        let copied = fs::read_to_string(right.path().join("7zFormat.txt")).unwrap();
        assert!(
            copied.starts_with("7z is the new archive format"),
            "{copied}"
        );

        // Unencrypted .7z and .jar open directly without password prompt
        for name in ["plain.7z", "app.jar"] {
            app.panels[0] = tc_core::panel::Panel::open(left.path()).unwrap();
            settle(&mut app);
            cursor_on(&mut app, name);
            key(&mut app, KeyCode::Enter);
            assert!(!matches!(app.mode, crate::app::Mode::Password(_)));
            wait(&mut app);
            settle(&mut app);
            assert!(app.panels[0].archive().is_some(), "{name} did not open");
        }
    }

    fn cursor_on_archive(app: &mut crate::app::App, name: &str) {
        let row = app.panels[0]
            .entries()
            .iter()
            .position(|e| e.name == name)
            .unwrap_or_else(|| panic!("{name} not in archive entries"));
        app.panels[0].set_cursor(row);
    }

    #[test]
    fn rar_header_encrypted_ctrl_right_opens_in_other_panel_and_jar_enter() {
        let left = tempfile::tempdir().unwrap();
        let right = tempfile::tempdir().unwrap();
        fs::write(left.path().join("hdr.rar"), unhex(RAR4_HEADER_ENC)).unwrap();
        make_zip(&left.path().join("pkg.apk"), "classes.txt", b"apk body");

        let mut app = two_panels(left.path(), right.path());
        cursor_on(&mut app, "hdr.rar");
        with(&mut app, KeyCode::Right, KeyModifiers::CONTROL);
        wait(&mut app);
        assert!(matches!(
            pw_form(&app).purpose,
            PasswordPurpose::Open { side: 1 }
        ));

        // Ctrl+V paste path via on_paste, then Esc cancels without side effects
        type_text(&mut app, "wrong-password");
        wait(&mut app);
        assert_eq!(pw_form(&app).error.as_deref(), Some("Wrong password"));
        password_form_never_in_error(pw_form(&app));
        key(&mut app, KeyCode::Esc);
        assert!(matches!(app.mode, crate::app::Mode::Normal));
        assert!(app.panels[0].archive().is_none() && app.panels[1].archive().is_none());

        cursor_on(&mut app, "hdr.rar");
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        app.on_paste("password".into());
        assert_eq!(pw_form(&app).password.text, "password");
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(
            app.panels[0].archive().is_some(),
            "RAR did not open with pasted password"
        );

        app.panels[0] = tc_core::panel::Panel::open(left.path()).unwrap();
        settle(&mut app);
        cursor_on(&mut app, "pkg.apk");
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(
            app.panels[0].archive().is_some(),
            ".apk did not open as zip"
        );
    }

    #[test]
    fn alt_f6_folder_and_validation_and_alt_shift_f6_stem_unpack() {
        let left = tempfile::tempdir().unwrap();
        let right = tempfile::tempdir().unwrap();
        fs::write(left.path().join("a.rar"), unhex(RAR4_DATA_ENC)).unwrap();
        fs::write(left.path().join("b.rar"), unhex(RAR5_AES_ENC)).unwrap();

        let mut app = two_panels(left.path(), right.path());
        for name in ["a.rar", "b.rar"] {
            cursor_on(&mut app, name);
            key(&mut app, KeyCode::Insert);
        }
        with(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        wait(&mut app);
        {
            let f = pw_form(&app);
            assert!(f.has_folder() && !f.is_open());
            assert_eq!(f.targets.len(), 2);
            assert_eq!(app.footer_keys(), &PASSWORD_UNPACK_FOOTER);
        }

        // Tab to Folder row, empty Folder shows inline error before any worker runs
        key(&mut app, KeyCode::Tab);
        assert_eq!(pw_form(&app).focus, 1);
        app.set_line("".into(), 0);
        key(&mut app, KeyCode::Enter);
        assert_eq!(pw_form(&app).error.as_deref(), Some("Folder is empty"));
        assert!(matches!(app.mode, crate::app::Mode::Password(_)));

        // Paste destination into Folder; password field still takes keys after BackTab
        app.on_paste("outdir".into());
        key(&mut app, KeyCode::BackTab);
        assert_eq!(pw_form(&app).focus, 0);
        type_keys(&mut app, "password");
        key(&mut app, KeyCode::F(4)); // F4 Unpack
        wait(&mut app);
        assert!(matches!(app.mode, crate::app::Mode::Normal));
        let dest = left.path().join("outdir");
        assert_eq!(fs::read(dest.join("file1.txt")).unwrap(), b"file1\n");
        assert!(fs::metadata(dest.join("hello.txt")).unwrap().len() > 0);
        assert!(left.path().join("a.rar").exists() && left.path().join("b.rar").exists());

        // Alt+Shift+F6: Folder row hidden, unpacks only selected into <stem>/
        for name in ["a.rar", "b.rar"] {
            cursor_on(&mut app, name);
            key(&mut app, KeyCode::Insert); // unselect both
        }
        cursor_on(&mut app, "a.rar");
        with(
            &mut app,
            KeyCode::F(6),
            KeyModifiers::ALT | KeyModifiers::SHIFT,
        );
        wait(&mut app);
        assert!(!pw_form(&app).has_folder());
        key(&mut app, KeyCode::Down);
        assert_eq!(pw_form(&app).focus, 0);
        assert!(pw_form(&app).line_mut_is_secret());
        type_text(&mut app, "password");
        wait(&mut app);
        assert_eq!(
            fs::read(left.path().join("a").join("file1.txt")).unwrap(),
            b"file1\n"
        );
        assert!(!left.path().join("b").exists());

        // Plain (unencrypted) .7z Alt+F6 keeps classic Transfer Folder prompt after probe
        fs::write(left.path().join("plain.7z"), unhex(SEVENZ_COPY)).unwrap();
        cursor_on(&mut app, "plain.7z");
        with(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        assert!(matches!(app.mode, crate::app::Mode::Work(_)));
        wait(&mut app);
        assert!(matches!(
            app.mode,
            crate::app::Mode::Transfer(crate::app::Op::Unpack, _, _)
        ));
        key(&mut app, KeyCode::Esc);
    }

    fn pack_one_age(src: &Path, target: &Path, pub_path: &Path) {
        let (p, c) = Default::default();
        archive::pack(
            &[src.to_path_buf()],
            target,
            PackOptions {
                format: tc_core::archive::Format::SingleAge,
                level: 6,
                extreme: false,
                age_pub: Some(pub_path.to_path_buf()),
                password: None,
            },
            &p,
            &c,
        )
        .unwrap();
    }

    #[test]
    fn mixed_age_and_password_batch_asks_age_key_then_password_and_unpacks_both() {
        let left = tempfile::tempdir().unwrap();
        let right = tempfile::tempdir().unwrap();
        #[allow(deprecated)]
        let sk = ::age::x25519::Identity::generate();
        use age::secrecy::ExposeSecret;
        let key_path = left.path().join("id.key");
        let pub_path = left.path().join("id.pub");
        fs::write(&key_path, format!("{}\n", sk.to_string().expose_secret())).unwrap();
        fs::write(&pub_path, format!("{}\n", sk.to_public())).unwrap();

        let note = left.path().join("notes.txt");
        fs::write(&note, b"age secret body").unwrap();
        pack_one_age(&note, &left.path().join("notes.txt.age"), &pub_path);
        fs::remove_file(&note).unwrap();
        fs::write(left.path().join("enc.rar"), unhex(RAR4_DATA_ENC)).unwrap();

        let mut app = two_panels(left.path(), right.path());
        for name in ["enc.rar", "notes.txt.age"] {
            cursor_on(&mut app, name);
            key(&mut app, KeyCode::Insert);
        }
        with(
            &mut app,
            KeyCode::F(6),
            KeyModifiers::ALT | KeyModifiers::SHIFT,
        );
        assert!(matches!(app.mode, crate::app::Mode::AgeKey(_)));

        // age key first; wrong-for-rar key still passes .age check, then password prompt
        app.age_file_picks.push_back(Some(key_path.clone()));
        key(&mut app, KeyCode::F(2));
        key(&mut app, KeyCode::Enter);
        assert!(matches!(app.mode, crate::app::Mode::Work(_)));
        wait(&mut app);
        assert!(pw_form(&app).age_ids.is_some());
        assert!(!pw_form(&app).has_folder());

        // wrong rar password fails verification for the batch: nothing extracted at all
        type_text(&mut app, "bad-rar-pw");
        wait(&mut app);
        assert_eq!(pw_form(&app).error.as_deref(), Some("Wrong password"));
        assert!(!left.path().join("enc").exists() && !left.path().join("notes.txt").exists());

        with(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL);
        type_text(&mut app, "password");
        wait(&mut app);
        assert!(matches!(app.mode, crate::app::Mode::Normal));
        assert_eq!(
            fs::read(left.path().join("notes.txt").join("notes.txt")).unwrap(),
            b"age secret body"
        );
        assert_eq!(
            fs::read(left.path().join("enc").join("file1.txt")).unwrap(),
            b"file1\n"
        );

        // Mixed batch with UNENCRYPTED rar after age key goes straight to unpack (no 2nd prompt)
        let note2 = left.path().join("second.txt");
        fs::write(&note2, b"second age body").unwrap();
        pack_one_age(&note2, &left.path().join("second.txt.age"), &pub_path);
        fs::remove_file(&note2).unwrap();
        fs::write(left.path().join("plain.7z"), unhex(SEVENZ_COPY)).unwrap();
        assert!(matches!(app.mode, crate::app::Mode::Normal));
        app.panels[0].unselect_all();
        for name in ["second.txt.age", "plain.7z"] {
            cursor_on(&mut app, name);
            key(&mut app, KeyCode::Insert);
        }
        with(
            &mut app,
            KeyCode::F(6),
            KeyModifiers::ALT | KeyModifiers::SHIFT,
        );
        app.age_file_picks.push_back(Some(key_path));
        key(&mut app, KeyCode::F(2));
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(
            matches!(app.mode, crate::app::Mode::Normal),
            "second batch ended in non-Normal mode (Message?)"
        );
        assert!(left.path().join("plain").is_dir());
        assert_eq!(
            fs::read(left.path().join("second.txt").join("second.txt")).unwrap(),
            b"second age body"
        );
    }

    #[test]
    fn password_never_saved_to_session_files_or_help_or_breadcrumbs_and_cancel_keys() {
        let left = tempfile::tempdir().unwrap();
        let right = tempfile::tempdir().unwrap();
        let cfg = tempfile::tempdir().unwrap();
        fs::write(left.path().join("enc.7z"), unhex(SEVENZ_ENCRYPTED)).unwrap();

        let mut app = two_panels(left.path(), right.path());
        app.config_dir = Some(cfg.path().to_path_buf());
        cursor_on(&mut app, "enc.7z");
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        let marker = "Zq9-Secret-Marker-42";
        type_keys(&mut app, marker);
        assert!(!pw_form(&app).subtitle().contains(marker));
        assert!(!pw_form(&app).password_view().text.contains(marker));

        key(&mut app, KeyCode::F(1));
        assert!(app.help);
        assert_eq!(app.help_text().1, crate::fmt::HELP_PASSWORD);
        assert!(!app.help_text().1.contains(marker));
        key(&mut app, KeyCode::F(1));
        assert!(!app.help);

        app.save_session().unwrap();
        for e in fs::read_dir(cfg.path()).unwrap().flatten() {
            if e.path().is_file() {
                let bytes = fs::read(e.path()).unwrap();
                assert!(
                    !String::from_utf8_lossy(&bytes).contains(marker),
                    "password found in {:?}",
                    e.path()
                );
            }
        }
        assert!(app.age_key_hist.is_empty());

        // F10 also closes; Esc during Checking returns cleanly
        key(&mut app, KeyCode::F(10));
        assert!(matches!(app.mode, crate::app::Mode::Normal));
        cursor_on(&mut app, "enc.7z");
        key(&mut app, KeyCode::Enter);
        assert!(matches!(app.mode, crate::app::Mode::Work(_)));
        wait(&mut app);
        assert!(matches!(app.mode, crate::app::Mode::Password(_)));
        key(&mut app, KeyCode::F(10));
        assert!(matches!(app.mode, crate::app::Mode::Normal));

        // cancel Checking worker via Esc on Mode::Work
        cursor_on(&mut app, "enc.7z");
        key(&mut app, KeyCode::Enter);
        assert!(matches!(app.mode, crate::app::Mode::Work(_)));
        key(&mut app, KeyCode::Esc);
        wait(&mut app);
        assert!(
            matches!(app.mode, crate::app::Mode::Normal)
                || matches!(app.mode, crate::app::Mode::Password(_))
        );

        assert!(is_pw_path(Path::new("x.rar")) && is_pw_path(Path::new("y.7Z")));
        assert!(is_pw_path(Path::new("z.zip")) && is_pw_path(Path::new("d.docx")));
        assert!(!is_pw_path(Path::new("z.age")) && !is_pw_path(Path::new("z.txt")));
        assert!(!is_pw_path(Path::new("z.rar.age")));
    }

    // test-only helpers on PasswordForm kept in tests via extension trait style functions
    trait FormTestExt {
        fn line_mut_is_secret(&self) -> bool;
    }
    impl FormTestExt for PasswordForm {
        fn line_mut_is_secret(&self) -> bool {
            let mut c = self.clone();
            c.line_mut().is_some_and(|l| l.secret)
        }
    }

    #[test]
    fn pack_dialog_types_include_7z_and_keep_read_only_formats_out() {
        use tc_core::archive::{Codec, Format};
        for f in [
            Format::Rar,
            Format::Cab,
            Format::Deb,
            Format::Rpm,
            Format::Tar(Codec::Zst),
            Format::Single(Codec::Zst),
            Format::Single(Codec::Lz4),
            Format::Single(Codec::Br),
        ] {
            assert!(!f.can_pack());
        }
        assert!(Format::SevenZ.can_pack());
        let left = tempfile::tempdir().unwrap();
        let right = tempfile::tempdir().unwrap();
        fs::write(left.path().join("x.txt"), b"hi").unwrap();
        let mut app = two_panels(left.path(), right.path());
        settle(&mut app);
        cursor_on(&mut app, "x.txt");
        with(&mut app, KeyCode::F(5), KeyModifiers::ALT);
        let crate::app::Mode::Pack(f) = &app.mode else {
            panic!("Alt+F5 did not open Pack");
        };
        assert_eq!(
            f.type_labels(),
            &[
                "zip", "xz", "tar.xz", "tar", "tar.gz", "tar.bz2", "gz", "bz2", "7z"
            ]
        );
        key(&mut app, KeyCode::Esc);
    }

    #[test]
    fn cab_non_probe_format_opens_views_and_unpacks_classic_paths() {
        let left = tempfile::tempdir().unwrap();
        let right = tempfile::tempdir().unwrap();
        fs::write(left.path().join("pkg.cab"), unhex(CAB_STORE)).unwrap();

        let mut app = two_panels(left.path(), right.path());
        cursor_on(&mut app, "pkg.cab");
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(
            app.panels[0].archive().is_some(),
            ".cab did not open directly"
        );
        cursor_on_archive(&mut app, "dir1");
        key(&mut app, KeyCode::Enter);
        settle(&mut app);
        cursor_on_archive(&mut app, "file1");
        key(&mut app, KeyCode::F(3));
        wait(&mut app);
        assert!(
            matches!(app.mode, crate::app::Mode::View { .. }),
            "F3 in .cab failed"
        );
        key(&mut app, KeyCode::Esc);
        app.tick();

        // fresh local panel: Alt+Shift+F6 unpacks .cab into pkg/ with no prompt at all
        app.panels[0] = tc_core::panel::Panel::open(left.path()).unwrap();
        settle(&mut app);
        cursor_on(&mut app, "pkg.cab");
        with(
            &mut app,
            KeyCode::F(6),
            KeyModifiers::ALT | KeyModifiers::SHIFT,
        );
        assert!(matches!(app.mode, crate::app::Mode::Work(_)));
        wait(&mut app);
        assert!(matches!(app.mode, crate::app::Mode::Normal));
        assert!(left.path().join("pkg").join("dir1").join("file1").is_file());
        assert!(
            left.path().join("pkg").join("empty").is_file(),
            "zero-size cab file missing"
        );

        // Alt+F6 on .cab asks classic Transfer Folder prompt (no password prompt)
        with(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        assert!(matches!(
            app.mode,
            crate::app::Mode::Transfer(crate::app::Op::Unpack, _, _)
        ));
        app.set_line(right.path().to_string_lossy().into_owned(), 0);
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(right.path().join("dir2").join("file2").is_file());
    }

    #[cfg(unix)] // non-UTF-8 folder bytes through age -> password and age -> direct paths
    #[test]
    fn mixed_unpack_preserves_non_utf8_folder_across_password_prompt() {
        use age::secrecy::ExposeSecret;
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let tmp = tempfile::tempdir().unwrap();
        let weird1 = tmp.path().join(OsStr::from_bytes(b"pw-out-\xff"));
        if fs::create_dir(&weird1).is_err() || fs::write(weird1.join("probe"), b"").is_err() {
            return; // APFS refuses non-UTF-8 names
        }
        fs::remove_file(weird1.join("probe")).unwrap();
        let left = tmp.path().join("src");
        fs::create_dir(&left).unwrap();

        #[allow(deprecated)]
        let sk = ::age::x25519::Identity::generate();
        let key_path = left.join("id.key");
        let pub_path = left.join("id.pub");
        fs::write(&key_path, format!("{}\n", sk.to_string().expose_secret())).unwrap();
        fs::write(&pub_path, format!("{}\n", sk.to_public())).unwrap();
        let note = tmp.path().join("notes.txt");
        fs::write(&note, b"age secret body").unwrap();
        pack_one_age(&note, &left.join("notes.txt.age"), &pub_path);
        fs::write(left.join("enc.rar"), unhex(RAR4_DATA_ENC)).unwrap();

        let mut app = two_panels(&left, &weird1);
        settle(&mut app);
        for name in ["enc.rar", "notes.txt.age"] {
            cursor_on(&mut app, name);
            key(&mut app, KeyCode::Insert);
        }
        with(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        assert!(matches!(&app.mode, crate::app::Mode::AgeKey(f) if f.folder_source() == weird1));
        app.age_file_picks.push_back(Some(key_path.clone()));
        key(&mut app, KeyCode::F(2));
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(matches!(&app.mode, crate::app::Mode::Password(f) if f.folder_source() == weird1));
        assert!(pw_form(&app).folder.text.contains('\u{fffd}'));

        type_text(&mut app, "password");
        wait(&mut app);
        settle(&mut app);
        assert_eq!(fs::read(weird1.join("file1.txt")).unwrap(), b"file1\n");
        assert_eq!(
            fs::read(weird1.join("notes.txt")).unwrap(),
            b"age secret body"
        );

        // Mixed age + UNENCRYPTED password-format archive takes no_password_needed path.
        let weird2 = tmp.path().join(OsStr::from_bytes(b"no-pw-out-\xfe"));
        fs::create_dir(&weird2).unwrap();
        fs::write(left.join("plain.7z"), unhex(SEVENZ_COPY)).unwrap();
        let note2 = tmp.path().join("notes2.txt");
        fs::write(&note2, b"second body").unwrap();
        pack_one_age(&note2, &left.join("notes2.txt.age"), &pub_path);

        app.panels[1] = tc_core::panel::Panel::open(&weird2).unwrap();
        app.panels[0].unselect_all();
        for name in ["plain.7z", "notes2.txt.age"] {
            cursor_on(&mut app, name);
            key(&mut app, KeyCode::Insert);
        }
        with(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        assert!(matches!(&app.mode, crate::app::Mode::AgeKey(f) if f.folder_source() == weird2));
        app.age_file_picks.push_back(Some(key_path));
        key(&mut app, KeyCode::F(2));
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        settle(&mut app);
        assert!(weird2.join("copy.txt").is_file());
        assert_eq!(fs::read(weird2.join("notes2.txt")).unwrap(), b"second body");

        for e in fs::read_dir(tmp.path()).unwrap() {
            let name = e.unwrap().file_name();
            let bytes = name.as_os_str().as_bytes();
            assert!(
                !bytes.windows(3).any(|w| w == b"\xef\xbf\xbd"),
                "lossy U+FFFD directory created: {name:?}"
            );
        }
    }

    #[test]
    fn mixed_age_pw_relative_folder_joins_active_panel_for_both_paths() {
        use age::secrecy::ExposeSecret;

        let tmp = tempfile::tempdir().unwrap();
        let other = tmp.path().join("other");
        let left = tmp.path().join("src");
        fs::create_dir_all(&other).unwrap();
        fs::create_dir_all(&left).unwrap();

        #[allow(deprecated)]
        let sk = ::age::x25519::Identity::generate();
        let key_path = left.join("id.key");
        let pub_path = left.join("id.pub");
        fs::write(&key_path, format!("{}\n", sk.to_string().expose_secret())).unwrap();
        fs::write(&pub_path, format!("{}\n", sk.to_public())).unwrap();

        let note = tmp.path().join("notes.txt");
        fs::write(&note, b"age secret body").unwrap();
        pack_one_age(&note, &left.join("notes.txt.age"), &pub_path);
        fs::write(left.join("enc.rar"), unhex(RAR4_DATA_ENC)).unwrap();

        let mut app = two_panels(&left, &other);
        settle(&mut app);
        for name in ["enc.rar", "notes.txt.age"] {
            cursor_on(&mut app, name);
            key(&mut app, KeyCode::Insert);
        }
        with(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        assert!(matches!(&app.mode, crate::app::Mode::AgeKey(_)));
        app.age_file_picks.push_back(Some(key_path.clone()));
        key(&mut app, KeyCode::F(2));
        let rel1 = format!("sub{}inner", std::path::MAIN_SEPARATOR);
        if let crate::app::Mode::AgeKey(f) = &mut app.mode {
            f.folder = tc_core::cmdline::LineEdit::from(rel1);
        }
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(
            matches!(&app.mode, crate::app::Mode::Password(f) if f.folder_source() == left.join("sub").join("inner")),
            "expected Password prompt with panel-joined folder, got another mode"
        );
        type_text(&mut app, "password");
        wait(&mut app);
        settle(&mut app);
        let dst1 = left.join("sub").join("inner");
        assert_eq!(fs::read(dst1.join("file1.txt")).unwrap(), b"file1\n");
        assert_eq!(
            fs::read(dst1.join("notes.txt")).unwrap(),
            b"age secret body"
        );

        // Mixed age + UNENCRYPTED password-format archive: no_password_needed path.
        fs::write(left.join("plain.7z"), unhex(SEVENZ_COPY)).unwrap();
        let note2 = tmp.path().join("notes2.txt");
        fs::write(&note2, b"second body").unwrap();
        pack_one_age(&note2, &left.join("notes2.txt.age"), &pub_path);

        app.panels[0].unselect_all();
        for name in ["plain.7z", "notes2.txt.age"] {
            cursor_on(&mut app, name);
            key(&mut app, KeyCode::Insert);
        }
        with(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        assert!(matches!(&app.mode, crate::app::Mode::AgeKey(_)));
        app.age_file_picks.push_back(Some(key_path));
        key(&mut app, KeyCode::F(2));
        let rel2 = format!("sub2{}deep", std::path::MAIN_SEPARATOR);
        if let crate::app::Mode::AgeKey(f) = &mut app.mode {
            f.folder = tc_core::cmdline::LineEdit::from(rel2);
        }
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        settle(&mut app);
        assert!(matches!(app.mode, crate::app::Mode::Normal));
        let dst2 = left.join("sub2").join("deep");
        assert!(dst2.join("copy.txt").is_file());
        assert_eq!(fs::read(dst2.join("notes2.txt")).unwrap(), b"second body");
    }

    const ZIP_CRYPTO_HEX: &str = "504b03041400010808002150c258c3c25fbc25000000170000000a0000007365637265742e7478740e43b00cb13e5e9da766155c4ba15a782b3f60a7d89bb08d73474eb17727dbb30b7278da07504b010214001400010808002150c258c3c25fbc25000000170000000a00000000000000000000000000000000007365637265742e747874504b05060000000001000100380000004d0000000000";

    fn pack_enc_zip(src: &Path, target: &Path, password: &str) {
        let (p, c) = Default::default();
        archive::pack(
            &[src.to_path_buf()],
            target,
            PackOptions {
                format: tc_core::archive::Format::Zip,
                password: Some(password.as_bytes().to_vec()),
                ..PackOptions::default()
            },
            &p,
            &c,
        )
        .unwrap();
    }

    #[test]
    fn zip_encrypted_open_prompts_reuses_password_for_view_copy_and_reads_zipcrypto() {
        let left = tempfile::tempdir().unwrap();
        let right = tempfile::tempdir().unwrap();
        let src = left.path().join("doc.txt");
        fs::write(&src, b"zip secret body").unwrap();
        pack_enc_zip(&src, &left.path().join("enc.zip"), "ZipSecret-42");
        fs::remove_file(&src).unwrap();
        make_zip(
            &left.path().join("plain.zip"),
            "inside.txt",
            b"plain zip body",
        );
        fs::write(left.path().join("legacy.zip"), unhex(ZIP_CRYPTO_HEX)).unwrap();

        let mut app = two_panels(left.path(), right.path());
        cursor_on(&mut app, "enc.zip");
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        {
            let f = pw_form(&app);
            assert!(f.is_open() && !f.has_folder());
            assert_eq!(f.password_view().text, "");
            assert_eq!(app.footer_keys(), &PASSWORD_OPEN_FOOTER);
            assert!(f.line_mut_is_secret());
        }

        type_text(&mut app, "wrong-pw");
        wait(&mut app);
        assert_eq!(pw_form(&app).error.as_deref(), Some("Wrong password"));
        assert!(pw_form(&app).password_view().text.chars().all(|c| c == '*'));
        password_form_never_in_error(pw_form(&app));

        with(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL);
        assert!(pw_form(&app).password.text.is_empty());
        type_text(&mut app, "ZipSecret-42");
        wait(&mut app);
        assert!(matches!(app.mode, crate::app::Mode::Normal));
        assert!(
            app.panels[0].archive().is_some(),
            "encrypted zip did not open"
        );

        // F3 view inside archive reuses password without re-prompt
        cursor_on_archive(&mut app, "doc.txt");
        key(&mut app, KeyCode::F(3));
        wait(&mut app);
        assert!(matches!(app.mode, crate::app::Mode::View { .. }));
        key(&mut app, KeyCode::Esc);
        app.tick();
        assert!(app.panels[0].archive().is_some());

        // Ctrl+R does not re-ask
        with(&mut app, KeyCode::Char('r'), KeyModifiers::CONTROL);
        settle(&mut app);
        assert!(!matches!(app.mode, crate::app::Mode::Password(_)));

        // F5 copy out reuses password without re-prompt
        cursor_on_archive(&mut app, "doc.txt");
        key(&mut app, KeyCode::F(5));
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert_eq!(
            fs::read(right.path().join("doc.txt")).unwrap(),
            b"zip secret body"
        );

        // plain zip opens without prompt after probe
        app.panels[0] = tc_core::panel::Panel::open(left.path()).unwrap();
        settle(&mut app);
        cursor_on(&mut app, "plain.zip");
        key(&mut app, KeyCode::Enter);
        assert!(!matches!(app.mode, crate::app::Mode::Password(_)));
        wait(&mut app);
        assert!(
            app.panels[0].archive().is_some(),
            "plain zip failed to open"
        );

        // ZipCrypto classic zip also prompts and decrypts on copy out
        app.panels[0] = tc_core::panel::Panel::open(left.path()).unwrap();
        settle(&mut app);
        cursor_on(&mut app, "legacy.zip");
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(matches!(app.mode, crate::app::Mode::Password(_)));
        type_text(&mut app, "Zq9-Zip-Secret");
        wait(&mut app);
        assert!(
            app.panels[0].archive().is_some(),
            "ZipCrypto zip did not open"
        );
        cursor_on_archive(&mut app, "secret.txt");
        key(&mut app, KeyCode::F(5));
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert_eq!(
            fs::read(right.path().join("secret.txt")).unwrap(),
            b"zip crypto secret body\n"
        );
    }

    #[test]
    fn zip_encrypted_alt_f6_batch_and_alt_shift_f6_unpack() {
        let left = tempfile::tempdir().unwrap();
        let right = tempfile::tempdir().unwrap();
        for (src_name, zip_name) in [("a.txt", "a.zip"), ("b.txt", "b.zip")] {
            let src = left.path().join(src_name);
            fs::write(&src, format!("body of {src_name}")).unwrap();
            pack_enc_zip(&src, &left.path().join(zip_name), "BatchPw9");
            fs::remove_file(&src).unwrap();
        }
        make_zip(&left.path().join("c.zip"), "c.txt", b"body of c.txt");

        let mut app = two_panels(left.path(), right.path());
        for name in ["a.zip", "b.zip", "c.zip"] {
            cursor_on(&mut app, name);
            key(&mut app, KeyCode::Insert);
        }
        with(&mut app, KeyCode::F(6), KeyModifiers::ALT);
        wait(&mut app);
        {
            let f = pw_form(&app);
            assert!(f.has_folder());
            assert_eq!(f.targets.len(), 3);
            assert_eq!(f.encrypted.len(), 2, "plain zip not pre-verified");
            assert_eq!(app.footer_keys(), &PASSWORD_UNPACK_FOOTER);
        }
        type_keys(&mut app, "BatchPw9");
        let out_dir = left.path().join("batch-out");
        key(&mut app, KeyCode::Tab);
        app.set_line(out_dir.to_string_lossy().into_owned(), 0);
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(
            matches!(app.mode, crate::app::Mode::Normal),
            "batch unpack failed"
        );
        assert_eq!(fs::read(out_dir.join("a.txt")).unwrap(), b"body of a.txt");
        assert_eq!(fs::read(out_dir.join("b.txt")).unwrap(), b"body of b.txt");
        assert_eq!(fs::read(out_dir.join("c.txt")).unwrap(), b"body of c.txt");
        assert!(left.path().join("a.zip").exists(), "source zip deleted");

        // Alt+Shift+F6 hides Folder and unpacks into <stem>/
        app.panels[0].unselect_all();
        cursor_on(&mut app, "b.zip");
        with(
            &mut app,
            KeyCode::F(6),
            KeyModifiers::ALT | KeyModifiers::SHIFT,
        );
        wait(&mut app);
        assert!(matches!(&app.mode, crate::app::Mode::Password(f) if !f.has_folder()));
        type_text(&mut app, "BatchPw9");
        wait(&mut app);
        assert_eq!(
            fs::read(left.path().join("b/b.txt")).unwrap(),
            b"body of b.txt"
        );
    }
}
