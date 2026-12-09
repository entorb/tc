use super::*;

#[test]
fn symlink_points_to_target_and_never_replaces() {
    let tmp = tempfile::tempdir().unwrap();
    if !dir_link(tmp.path(), &tmp.path().join("probe")) {
        return;
    }
    let (t, l) = (tmp.path().join("t"), tmp.path().join("l"));
    fs::write(&t, "x").unwrap();
    symlink(&t, &l).unwrap();
    assert_eq!(fs::read_link(&l).unwrap(), t);
    assert!(symlink(&t, &l).is_err());
    assert_eq!(fs::read_link(&l).unwrap(), t);
    // dangling link counts as existing
    let d = tmp.path().join("d");
    symlink(Path::new("nowhere"), &d).unwrap();
    assert!(symlink(&t, &d).is_err());
    assert_eq!(fs::read_link(&d).unwrap(), Path::new("nowhere"));
    // existing file untouched
    assert!(symlink(&l, &t).is_err());
    assert_eq!(fs::read(&t).unwrap(), b"x");
}

#[test]
fn hard_link_shares_content_and_refuses_dirs_and_existing() {
    let tmp = tempfile::tempdir().unwrap();
    let (t, l) = (tmp.path().join("t"), tmp.path().join("l"));
    fs::write(&t, "x").unwrap();
    hard_link(&t, &l).unwrap();
    fs::write(&t, "y").unwrap();
    assert_eq!(fs::read(&l).unwrap(), b"y");
    assert!(hard_link(&t, &l).is_err());
    let dir = tmp.path().join("dir");
    fs::create_dir(&dir).unwrap();
    assert!(hard_link(&dir, &tmp.path().join("dl")).is_err());
    assert!(!tmp.path().join("dl").exists());
}

#[test]
fn touch_never_truncates() {
    let tmp = tempfile::tempdir().unwrap();
    let f = touch(tmp.path(), OsStr::new("a")).unwrap();
    assert_eq!(fs::read(&f).unwrap(), b"");
    fs::write(&f, "keep").unwrap();
    assert!(touch(tmp.path(), OsStr::new("a")).is_err());
    assert_eq!(fs::read(&f).unwrap(), b"keep");
    assert!(touch(tmp.path(), OsStr::new("a/b")).is_err());
}

fn run(
    mv: bool,
    src: &Path,
    target: &Path,
    mut d: impl FnMut(&Path, &Path) -> Decision,
) -> Result<()> {
    let p = Progress::default();
    if mv {
        super::move_(src, target, &mut d, &p)
    } else {
        super::copy(src, target, &mut d, &p)
    }
}

fn copy(src: &Path, target: &Path) -> Result<()> {
    run(false, src, target, |_, _| Decision::Cancel)
}

fn move_(src: &Path, target: &Path) -> Result<()> {
    run(true, src, target, |_, _| Decision::Cancel)
}

fn tree(root: &Path) -> PathBuf {
    let src = root.join("src");
    fs::create_dir_all(src.join("sub")).unwrap();
    fs::write(src.join("a.txt"), "a").unwrap();
    fs::write(src.join("sub/b.txt"), "b").unwrap();
    src
}

/// Progress with an error handler giving `answers` in turn (then Cancel).
fn asking(answers: &[Recover]) -> Progress {
    let left = Mutex::new(answers.to_vec());
    Progress {
        on_error: Some(Box::new(move |_, _| {
            let mut l = left.lock().unwrap();
            if l.is_empty() {
                Recover::Cancel
            } else {
                l.remove(0)
            }
        })),
        ..Default::default()
    }
}

#[test]
fn retry_skip_cancel() {
    let fail = || Err(Error::InvalidName("x".into()));
    let mut tries = 0;
    let p = asking(&[Recover::Retry, Recover::Retry]);
    let ok = p.retry(Path::new("f"), || {
        tries += 1;
        if tries < 3 { fail() } else { Ok(()) }
    });
    assert_eq!((ok.unwrap(), tries), (true, 3));
    let p = asking(&[Recover::Skip]);
    assert!(!p.retry(Path::new("f"), fail).unwrap());
    assert_eq!(p.skipped.load(Ordering::Relaxed), 1);
    assert!(matches!(
        asking(&[]).retry(Path::new("f"), fail),
        Err(Error::Cancelled)
    ));
    // no handler: the error itself, as before
    let none = Progress::default().retry(Path::new("f"), fail);
    assert!(matches!(none, Err(Error::InvalidName(_))));
}

/// An unreadable file is skipped and the rest copied; a delete keeps the directory that
/// holds a skipped file.
#[cfg(unix)] // file modes are Unix-only
#[test]
fn skipped_file_keeps_its_source() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let src = tree(tmp.path());
    let locked = src.join("sub/b.txt");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&locked).is_ok() {
        return; // root reads anything
    }
    let p = asking(&[Recover::Skip]);
    let dst = tmp.path().join("dst");
    super::copy(&src, &dst, &mut |_, _| Decision::Cancel, &p).unwrap();
    assert_eq!(read(dst.join("a.txt")), "a");
    assert!(!dst.join("sub/b.txt").exists()); // no partial file
    assert_eq!(p.skipped.load(Ordering::Relaxed), 1);
    // delete: a locked dir keeps its file, the user skips, the dir stays, the rest goes
    let sub = dst.join("sub");
    fs::write(sub.join("c.txt"), "c").unwrap();
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o500)).unwrap();
    let p = asking(&[Recover::Skip]);
    remove(&dst, &p).unwrap();
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(sub.join("c.txt").exists() && !dst.join("a.txt").exists());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
}

#[cfg(unix)] // sockets and FIFOs are Unix-only
#[test]
fn copy_skips_sockets_and_fifos() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tree(tmp.path());
    let _sock = std::os::unix::net::UnixListener::bind(src.join("d.sock")).unwrap();
    // rustix has no mknodat on macOS; the POSIX tool works everywhere
    let made = std::process::Command::new("mkfifo")
        .arg(src.join("sub/pipe"))
        .status()
        .unwrap();
    assert!(made.success());
    copy(&src, &tmp.path().join("dst")).unwrap(); // a FIFO open would hang here
    let dst = tmp.path().join("dst");
    assert_eq!(fs::read_to_string(dst.join("sub/b.txt")).unwrap(), "b");
    assert!(!dst.join("d.sock").exists() && !dst.join("sub/pipe").exists());
    // overwriting a file with a FIFO fails and keeps the file
    let ask = |_: &Path, _: &Path| Decision::Overwrite;
    let r = run(false, &src.join("sub/pipe"), &dst.join("a.txt"), ask);
    assert!(matches!(r, Err(Error::Special(_))));
    assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "a");
    // viewer, editor, find and remote uploads refuse it instead of blocking
    assert!(super::open_regular(&src.join("sub/pipe")).is_err());
}

/// Directory symlink; false where the user may not create symlinks (Windows without
/// developer mode or admin rights).
fn dir_link(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_dir(target, link);
    match made {
        Ok(()) => true,
        Err(e) if cfg!(windows) && e.raw_os_error() == Some(1314) => false,
        Err(e) => panic!("{e}"),
    }
}

/// Make `path` unreadable for this process while the guard lives; `None` as root.
#[cfg(unix)]
fn lock(path: &Path) -> Option<Box<dyn std::any::Any>> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
    fs::read(path)
        .is_err()
        .then(|| Box::new(()) as Box<dyn std::any::Any>)
}

/// Make `path` unreadable for this process while the guard (an exclusive handle) lives.
#[cfg(windows)]
fn lock(path: &Path) -> Option<Box<dyn std::any::Any>> {
    use std::os::windows::fs::OpenOptionsExt;
    let f = fs::File::options().read(true).share_mode(0).open(path);
    Some(Box::new(f.unwrap()))
}

fn set_readonly(path: &Path, on: bool) {
    let mut perm = fs::metadata(path).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(on);
    fs::set_permissions(path, perm).unwrap();
}

/// Paths beyond Windows' MAX_PATH (260) take the stream copy.
#[test]
fn copy_and_delete_long_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let mut deep = tmp.path().join("src");
    for i in 0..6 {
        deep.push(format!("{i}{}", "d".repeat(50)));
    }
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("f.txt"), "deep").unwrap();
    let dst = tmp.path().join("dst");
    copy(&tmp.path().join("src"), &dst).unwrap();
    let rel = deep.strip_prefix(tmp.path().join("src")).unwrap();
    assert_eq!(read(dst.join(rel).join("f.txt")), "deep");
    let p = Progress::default();
    remove(&dst, &p).unwrap();
    assert!(!dst.exists());
}

/// Read-only files (git objects) keep the flag on copy and can be replaced and deleted.
#[test]
fn read_only_files_copy_replace_and_delete() {
    let (_t, src, dst) = clash();
    set_readonly(&src.join("a.txt"), true);
    set_readonly(&dst.join("a.txt"), true);
    copy(&src.join("a.txt"), &dst.join("b.txt")).unwrap();
    assert!(
        fs::metadata(dst.join("b.txt"))
            .unwrap()
            .permissions()
            .readonly()
    );
    run(false, &src.join("a.txt"), &dst.join("a.txt"), |_, _| {
        Decision::Overwrite
    })
    .unwrap();
    assert_eq!(read(dst.join("a.txt")), "a");
    delete(&dst.join("b.txt")).unwrap();
    assert!(!dst.join("b.txt").exists());
    remove(&src, &Progress::default()).unwrap();
    assert!(!src.exists());
}

#[test]
fn copy_dir_recursive() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tree(tmp.path());
    let dst = tmp.path().join("dst");
    fs::create_dir(&dst).unwrap();
    copy(&src, &dst.join("src")).unwrap();
    assert_eq!(fs::read_to_string(dst.join("src/sub/b.txt")).unwrap(), "b");
    assert!(src.join("a.txt").exists());
}

/// Many files in nested and read-only directories go through the parallel workers.
#[test]
fn copy_many_files_into_read_only_dirs() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    for d in 0..5 {
        fs::create_dir_all(src.join(format!("d{d}/e"))).unwrap();
        for f in 0..40 {
            fs::write(src.join(format!("d{d}/e/{f}")), format!("{d}-{f}")).unwrap();
        }
        let ro = src.join(format!("d{d}"));
        let mut perm = fs::metadata(&ro).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(&ro, perm).unwrap();
    }
    let p = Progress::default();
    super::copy(
        &src,
        &tmp.path().join("dst"),
        &mut |_, _| Decision::Cancel,
        &p,
    )
    .unwrap();
    assert_eq!(p.files.load(Ordering::Relaxed), 200);
    let got = fs::read_to_string(tmp.path().join("dst/d4/e/39")).unwrap();
    assert_eq!(got, "4-39");
    assert!(
        fs::metadata(tmp.path().join("dst/d0"))
            .unwrap()
            .permissions()
            .readonly()
    );
    for d in 0..5 {
        for root in ["src", "dst"] {
            let dir = tmp.path().join(format!("{root}/d{d}"));
            let mut perm = fs::metadata(&dir).unwrap().permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            fs::set_permissions(&dir, perm).unwrap();
        }
    }
}

#[test]
fn never_overwrites() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tree(tmp.path());
    let dst = tmp.path().join("dst");
    fs::create_dir(&dst).unwrap();
    fs::write(dst.join("a.txt"), "keep").unwrap();
    assert!(matches!(
        copy(&src.join("a.txt"), &dst.join("a.txt")),
        Err(Error::Cancelled)
    ));
    assert!(matches!(
        move_(&src.join("a.txt"), &dst.join("a.txt")),
        Err(Error::Cancelled)
    ));
    assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "keep");
    assert!(src.join("a.txt").exists());
}

#[test]
fn overwrite_keeps_mtime_and_spares_foreign_temp_names() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tree(tmp.path());
    let dst = tmp.path().join("dst");
    fs::create_dir(&dst).unwrap();
    fs::write(dst.join("a.txt"), "old").unwrap();
    fs::write(dst.join(".tc-tmp-a.txt"), "mine").unwrap();
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    fs::File::options()
        .write(true)
        .open(src.join("a.txt"))
        .unwrap()
        .set_modified(t)
        .unwrap();
    run(false, &src.join("a.txt"), &dst.join("a.txt"), |_, _| {
        Decision::Overwrite
    })
    .unwrap();
    assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "a");
    assert_eq!(
        fs::read_to_string(dst.join(".tc-tmp-a.txt")).unwrap(),
        "mine"
    );
    assert_eq!(fs::read_dir(&dst).unwrap().count(), 2); // no temp dir left
    let mtime = |p: &Path| fs::metadata(p).unwrap().modified().unwrap();
    assert_eq!(mtime(&dst.join("a.txt")), t);
    copy(&src.join("a.txt"), &dst.join("b.txt")).unwrap();
    assert_eq!(mtime(&dst.join("b.txt")), t);
}

#[test]
fn copies_big_file_in_chunks_with_progress() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("big");
    let data: Vec<u8> = (0..3 * CHUNK + 7).map(|i| (i % 251) as u8).collect();
    fs::write(&src, &data).unwrap();
    let p = Progress::default();
    super::copy(
        &src,
        &tmp.path().join("out"),
        &mut |_, _| Decision::Cancel,
        &p,
    )
    .unwrap();
    assert!(fs::read(tmp.path().join("out")).unwrap() == data);
    assert_eq!(p.done.load(Ordering::Relaxed), data.len() as u64);
    assert_eq!(p.files.load(Ordering::Relaxed), 1);
}

#[test]
fn refuses_into_itself() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tree(tmp.path());
    assert!(matches!(
        copy(&src, &src.join("sub/src")),
        Err(Error::IntoItself(_))
    ));
    assert!(matches!(
        move_(&src, &src.join("sub/src")),
        Err(Error::IntoItself(_))
    ));
}

#[test]
fn copy_and_move_with_new_name() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tree(tmp.path());
    copy(&src.join("a.txt"), &src.join("c.txt")).unwrap();
    move_(&src.join("c.txt"), &src.join("d.txt")).unwrap();
    assert!(!src.join("c.txt").exists());
    assert_eq!(fs::read_to_string(src.join("d.txt")).unwrap(), "a");
    assert!(src.join("a.txt").exists());
}

#[test]
fn move_file() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tree(tmp.path());
    move_(&src.join("a.txt"), &src.join("sub/a.txt")).unwrap();
    assert!(!src.join("a.txt").exists());
    assert!(src.join("sub/a.txt").exists());
}

#[test]
fn mkdir_validates_name() {
    let tmp = tempfile::tempdir().unwrap();
    for bad in ["", ".", "..", "a/b"] {
        assert!(
            matches!(
                mkdir(tmp.path(), OsStr::new(bad)),
                Err(Error::InvalidName(_))
            ),
            "{bad}"
        );
    }
    assert!(mkdir(tmp.path(), OsStr::new("new")).unwrap().is_dir());
    assert!(mkdir(tmp.path(), OsStr::new("new")).is_err());
}

#[test]
fn symlinks_copied_and_deleted_as_links() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tree(tmp.path());
    let outside = tmp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), "").unwrap();
    if !dir_link(&outside, &src.join("link")) {
        return;
    }
    dir_link(&tmp.path().join("gone"), &src.join("dangling"));
    let dst = tmp.path().join("dst");
    fs::create_dir(&dst).unwrap();
    copy(&src, &dst.join("src")).unwrap();
    assert!(
        fs::symlink_metadata(dst.join("src/link"))
            .unwrap()
            .is_symlink()
    );
    let dangling = fs::symlink_metadata(dst.join("src/dangling")).unwrap();
    assert!(dangling.is_symlink());
    delete(&src).unwrap();
    assert!(!src.exists());
    assert!(outside.join("keep").exists());
}

#[test]
fn failed_copy_cleans_partial_target() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tree(tmp.path());
    let Some(_lock) = lock(&src.join("sub/b.txt")) else {
        return;
    };
    let dst = tmp.path().join("dst");
    fs::create_dir(&dst).unwrap();
    assert!(copy(&src, &dst.join("src")).is_err());
    assert!(!dst.join("src").exists());
    assert!(src.join("a.txt").exists());
}

/// src/a.txt = "a", dst/a.txt = "old", dst/a.txt older than src.
fn clash() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let src = tree(tmp.path());
    let dst = tmp.path().join("dst");
    fs::create_dir(&dst).unwrap();
    fs::write(dst.join("a.txt"), "old").unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    fs::File::options()
        .write(true)
        .open(dst.join("a.txt"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    (tmp, src, dst)
}

fn read(p: PathBuf) -> String {
    fs::read_to_string(p).unwrap()
}

#[test]
fn skip_and_overwrite() {
    let (_t, src, dst) = clash();
    run(false, &src.join("a.txt"), &dst.join("a.txt"), |_, _| {
        Decision::Skip
    })
    .unwrap();
    assert_eq!(read(dst.join("a.txt")), "old");
    run(false, &src.join("a.txt"), &dst.join("a.txt"), |_, _| {
        Decision::Overwrite
    })
    .unwrap();
    assert_eq!(read(dst.join("a.txt")), "a");
    assert!(src.join("a.txt").exists());
    assert_eq!(fs::read_dir(&dst).unwrap().count(), 1); // no temp left
}

#[test]
fn overwrite_if_newer() {
    let (_t, src, dst) = clash();
    assert!(is_newer(&src.join("a.txt"), &dst.join("a.txt")));
    assert!(!is_newer(&dst.join("a.txt"), &src.join("a.txt")));
    let newer = |s: &Path, t: &Path| {
        if is_newer(s, t) {
            Decision::Overwrite
        } else {
            Decision::Skip
        }
    };
    run(false, &src.join("a.txt"), &dst.join("a.txt"), newer).unwrap();
    assert_eq!(read(dst.join("a.txt")), "a");
}

#[test]
fn rename_and_invalid_rename() {
    let (_t, src, dst) = clash();
    let ren = |n: &str| {
        let n = OsString::from(n);
        move |_: &Path, _: &Path| Decision::Rename(n.clone())
    };
    run(true, &src.join("a.txt"), &dst.join("a.txt"), ren("b.txt")).unwrap();
    assert_eq!(read(dst.join("b.txt")), "a");
    assert_eq!(read(dst.join("a.txt")), "old");
    assert!(!src.join("a.txt").exists());
    fs::write(src.join("a.txt"), "a").unwrap();
    let r = run(false, &src.join("a.txt"), &dst.join("a.txt"), ren("x/y"));
    assert!(matches!(r, Err(Error::InvalidName(_))));
}

#[test]
fn move_overwrite_deletes_source_after() {
    let (_t, src, dst) = clash();
    run(true, &src.join("a.txt"), &dst.join("a.txt"), |_, _| {
        Decision::Overwrite
    })
    .unwrap();
    assert_eq!(read(dst.join("a.txt")), "a");
    assert!(!src.join("a.txt").exists());
}

#[test]
fn merge_dirs_with_per_file_conflicts() {
    let (_t, src, dst) = clash();
    fs::create_dir(dst.join("src")).unwrap();
    fs::write(dst.join("src/a.txt"), "keep").unwrap();
    let mut asked = 0;
    run(true, &src, &dst.join("src"), |_, _| {
        asked += 1;
        Decision::Skip
    })
    .unwrap();
    assert_eq!(asked, 1);
    assert_eq!(read(dst.join("src/a.txt")), "keep");
    assert_eq!(read(dst.join("src/sub/b.txt")), "b");
    assert!(src.join("a.txt").exists()); // skipped file keeps its dir alive
    assert!(!src.join("sub").exists());
}

#[test]
fn dir_file_mismatch_is_error() {
    let (_t, src, dst) = clash();
    let r = run(false, &src.join("sub"), &dst.join("a.txt"), |_, _| {
        Decision::Overwrite
    });
    assert!(matches!(r, Err(Error::TypeMismatch(_))));
    fs::create_dir(dst.join("sub")).unwrap();
    let r = run(false, &src.join("a.txt"), &dst.join("sub"), |_, _| {
        Decision::Overwrite
    });
    assert!(matches!(r, Err(Error::TypeMismatch(_))));
    assert_eq!(read(dst.join("a.txt")), "old");
}

#[test]
fn same_file_refused() {
    let (_t, src, _dst) = clash();
    let r = run(false, &src.join("a.txt"), &src.join("a.txt"), |_, _| {
        Decision::Overwrite
    });
    assert!(matches!(r, Err(Error::Exists(_))));
    assert_eq!(read(src.join("a.txt")), "a");
}

#[test]
fn failed_overwrite_keeps_old_target() {
    let (_t, src, dst) = clash();
    let locked = src.join("a.txt");
    let Some(_lock) = lock(&locked) else {
        return;
    };
    let r = run(false, &locked, &dst.join("a.txt"), |_, _| {
        Decision::Overwrite
    });
    assert!(r.is_err());
    assert_eq!(read(dst.join("a.txt")), "old");
    assert_eq!(fs::read_dir(&dst).unwrap().count(), 1); // temp removed
}

#[test]
fn cancel_flag_stops() {
    let (_t, src, dst) = clash();
    let p = Progress::default();
    p.cancel.store(true, Ordering::Relaxed);
    let r = super::copy(&src, &dst.join("new"), &mut |_, _| Decision::Skip, &p);
    assert!(matches!(r, Err(Error::Cancelled)));
    assert!(!dst.join("new").exists());
}

/// Cancel after the first chunk of a 2 GiB sparse file (never fully read).
#[test]
#[cfg_attr(target_os = "macos", ignore = "APFS clones the file at once")]
fn cancel_mid_file_leaves_no_partial() {
    let (_t, src, dst) = clash();
    let big = src.join("big");
    fs::File::create(&big).unwrap().set_len(2 << 30).unwrap();
    fs::File::create(dst.join("big"))
        .unwrap()
        .set_len(7)
        .unwrap();
    for (name, d) in [("new", Decision::Skip), ("big", Decision::Overwrite)] {
        let p = Progress::default();
        let r = std::thread::scope(|s| {
            s.spawn(|| {
                while p.done.load(Ordering::Relaxed) == 0 {
                    std::thread::yield_now();
                }
                p.cancel.store(true, Ordering::Relaxed);
            });
            super::copy(&big, &dst.join(name), &mut |_, _| d.clone(), &p)
        });
        assert!(matches!(r, Err(Error::Cancelled)));
        assert!(p.done.load(Ordering::Relaxed) < 2 << 30);
    }
    assert!(!dst.join("new").exists());
    assert_eq!(fs::metadata(dst.join("big")).unwrap().len(), 7);
    assert_eq!(fs::read_dir(&dst).unwrap().count(), 2); // a.txt, big: no temp
    assert_eq!(fs::metadata(&big).unwrap().len(), 2 << 30);
}

#[test]
fn scan_counts_and_progress_advances() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tree(tmp.path());
    let p = Progress::default();
    scan(std::slice::from_ref(&src), &p);
    assert_eq!(p.total.load(Ordering::Relaxed), 2);
    assert_eq!(p.files_total.load(Ordering::Relaxed), 2);
    super::copy(&src, &tmp.path().join("c"), &mut |_, _| Decision::Skip, &p).unwrap();
    assert_eq!(p.done.load(Ordering::Relaxed), 2);
    assert_eq!(p.files.load(Ordering::Relaxed), 2);
    assert_eq!(p.dirs.load(Ordering::Relaxed), 2);
    assert_eq!(p.dirs_done.load(Ordering::Relaxed), 2);
}

#[test]
fn remove_counts_and_keeps_symlink_target() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tree(tmp.path());
    let outside = tmp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), "k").unwrap();
    if !dir_link(&outside, &src.join("sub/link")) {
        return;
    }
    let p = Progress::default();
    scan(std::slice::from_ref(&src), &p);
    remove(&src, &p).unwrap();
    assert!(!src.exists());
    assert!(outside.join("keep").exists());
    for (done, total) in [
        (&p.done, &p.total),
        (&p.files, &p.files_total),
        (&p.dirs_done, &p.dirs),
    ] {
        assert_eq!(done.load(Ordering::Relaxed), total.load(Ordering::Relaxed));
    }
    assert_eq!(p.files.load(Ordering::Relaxed), 3);
    assert_eq!(p.dirs_done.load(Ordering::Relaxed), 2);
}

/// The guard against a directory swapped for a symlink mid-delete.
#[cfg(unix)]
#[test]
fn remove_never_opens_a_symlink_as_directory() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("real")).unwrap();
    std::os::unix::fs::symlink(tmp.path().join("real"), tmp.path().join("swapped")).unwrap();
    let dir = fs::File::open(tmp.path()).unwrap();
    assert!(super::unix_remove::open_dir(&dir, OsStr::new("real")).is_ok());
    assert!(super::unix_remove::open_dir(&dir, OsStr::new("swapped")).is_err());
}

#[test]
fn remove_stops_on_cancel() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tree(tmp.path());
    let p = Progress::default();
    p.cancel.store(true, Ordering::Relaxed);
    assert!(matches!(remove(&src, &p), Err(Error::Cancelled)));
    assert!(src.join("a.txt").exists());
}
