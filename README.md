# Torben's Commander

[![Lines of Code](https://sonarcloud.io/api/project_badges/measure?project=entorb_tc&metric=ncloc)](https://sonarcloud.io/summary/overall?id=entorb_tc)
[![Security issues](https://sonarcloud.io/api/project_badges/measure?project=entorb_tc&metric=software_quality_security_issues)](https://sonarcloud.io/summary/overall?id=entorb_tc)

Since I use computers there has always been a two-panel filemanager at my fingertips:
[Norton Commander](https://en.wikipedia.org/wiki/Norton_Commander), [Midnight Commander](https://github.com/MidnightCommander/mc), [Krusader](https://github.com/kde/krusader), [Total Commander](https://www.ghisler.com), ...

Now there is one more, to rule them all ;-)

Written (by AI) in Rust, with focus on performance, available for MacOS, Windows, and Linux, see [Releases](https://github.com/entorb/tc/releases)

## Inspired by

The file managers
[Norton Commander](https://en.wikipedia.org/wiki/Norton_Commander),
[Midnight Commander](https://github.com/MidnightCommander/mc),
[Krusader](https://github.com/kde/krusader),
[Total Commander](https://www.ghisler.com),
[Double Commander](https://github.com/doublecmd/doublecmd),
[yazi](https://github.com/sxyazi/yazi)

Adding features of
[ncdu](https://dev.yorhel.nl/ncdu),
[top/btop](https://github.com/aristocratos/btop) and
[QDirStat](https://github.com/shundhammer/qdirstat).

## Features

### Panels

![Panels](screenshots/panel.png)

- Norton Commander look, two panels with tabs
- Total Commander keys (`F1` lists them all)
- SSH, SFTP, FTP, Docker / Podman / Kubernetes containers via `CTRL+N`
- `LEFT` / `RIGHT` go to the parent or into the directory under the cursor
- Sort by name, extension, date, size
- Filter by `/` or `CTRL+S`
- Quick search by typing
- Select by `SHIFT`, mouse, glob mask, or all `CTRL+A`
- Drag and drop: panel to panel (copy, `SHIFT` move), from the file manager into a panel; out of tc on Windows and macOS
- History `ALT+DOWN`, bookmarks `CTRL+D`, popular directories `CTRL+Z`
- Branch view `CTRL+B`: all files below the directory as one flat list (local only)
- Sync browsing `CTRL+K`: enter same sub dir in different panels
- Compare panels `CTRL+Y`
- Multiple panel tabs
- Git-ignored entries shown dim (local only)
- Copy `F5`, move `F6`, delete `F8` run in a worker with progress and ETA, supports SSH
- Symlinks `CTRL+SHIFT+F5`, hard links in the `F9` menu

### Dir Size (`ncdu`) `CTRL+SPACE`

![Dir Size](screenshots/ncdu.png)

- locate biggest files and directories
- measured by bytes or file count
- local or via SSH
- table and cluster map
- delete: file or its directory
- scan filter: include / exclude name masks, skip gitignored (local only)

### Processes Manager (`top`) `CTRL+P`

![Processes](screenshots/top.png)

- CPU, memory, load
- charts since opening: CPU, memory, network, disk; per core on click or `F2`; memory per process name as bars on click or `F3` (older points averaged; servers: Linux only)
- sort, filter, kill, copy command line (`CTRL+C`)
- local or remote (SSH/SFTP)

### Multi-file rename `CTRL+M`

![Multi-rename](screenshots/rename.png)

- masks, regex, counter, clean-up options
- `CTRL+Z` for undo

### Find files `CTRL+F`

![Find files](screenshots/find.png)

- name masks, exclude files and folders, skip gitignored, content, size, date
- feed results as panel

### Sync Dirs `CTRL+E`

![Sync Dirs](screenshots/sync.png)

- lists the files that differ, at once; top level only (no subdirectories)
- one way: left -> right or right -> left, optionally mirrored (extras on the target deleted)
- local or remote; remote copies get the copy time, so compare by size there

### Command line

- `:` runs a command in the panel directory (local or via SSH)
- `F9` menu opens a terminal in it

### Archives

- `.zip`, `.tar`, `.tar.gz`, `.tar.bz2`, `.tar.xz`, `.gz`, `.bz2`, `.xz` open as directories in panel
- read-only in the panel; pack `ALT+F5` into any of these types (single-file types take one file), unpack `ALT+F6`, into a directory named after the archive `ALT+SHIFT+F6` (refuses when a top-level name exists in the target; links not extracted)

### Remote (SSH, SFTP, FTP, FTPS, Docker containers) `CTRL+N`

- Saved connections, added in a form with a type dropdown; passwords are asked on connect, never stored
- Docker, Podman, Kubernetes: pick a running container; runs `docker|podman|kubectl exec`, needs `sh`, `find`, `stat` in the container (no distroless), current kubectl context only
- SFTP checks `~/.ssh/known_hosts`
- FTP anonymous by default
- FTPS explicit TLS
- Limits: no SMB, no reconnect, symlinks not created remotely, permissions and times not copied

### Viewer `F3` and Editor `F4`

![Editor](screenshots/editor.png)
![Log viewer](screenshots/log.png)

- Viewer `F3`: stream supports huge files: search, go to line, hex view (`h`), encodings
- Editor `F4` (new file `Shift+F3`): syntax colors for common languages, minor format on save
- `Enter` on `.log`, `.csv`, `.tsv` opens the viewer too (other files: default application)
- Viewer and Editor: CSV/TSV column colors, separator guessed (click `sep` to change); log colors (time, level, service) for common formats (log4j, syslog, access, JSON lines, glog, W3C, ...); guesses per line, quotes line-local
- External editor `Shift+F4`: VS Code by default
- Mouse: drag, double click (word), triple click (line), right-click menu, middle-click paste (Linux)
- SQLite viewer `F3` / `Enter` (`.db`, `.sqlite`, `.sqlite3`): read-only browser: tables, views, rows page by page, schema, own SQL, filter, sort, copy, CSV export; locked files open as a snapshot; no editing, no encrypted databases

![SQLite viewer](screenshots/sqlite.png)

### Inline help `F1`

- lists all features and keys per tool

### Config

- Plain text in `$XDG_CONFIG_HOME/tc/` (`~/.config/tc/`, `%APPDATA%\tc\`)
- `F9` → Tools → Delete config files removes them.
- `F9` → Tools → Project on GitHub opens the repository in the browser.
- Crash and error reports: panics (message, stack trace, OS, tc version) and error popups (text, code location; not usage hints), each with the last command keys (no typed text) and panel kinds (local, remote, archive, list), go to Sentry via the update check proxy; no host name, IP or home path; in error popups paths, file names, servers and quoted text are masked by pattern (a bare name can slip through); release builds only, no off switch

### Planned Features

- SMB shares: the `smb` crate pins pre-release crypto crates that conflict with russh; add once they release against `curve25519-dalek` 5.0.0

## Build and run

Needs stable Rust (`rustup`, edition 2024). From the repo root:

```sh
scripts/build.sh/.cmd  # release binaries into target/release
scripts/run.sh/.cmd    # build and run
scripts/run_checks.sh  # same checks as CI
```

Opens in the current directory; extra arguments are passed on. On Linux `tc` needs X11 or Wayland with `libxkbcommon` and OpenGL.

Releases are zips, the binaries are not signed:

- macOS: `xattr -d com.apple.quarantine ./tc`
- Windows: SmartScreen **More info → Run anyway**, or `Unblock-File .\tc.exe`
