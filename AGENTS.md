# AGENTS.md

## Product

Torben's Commander (`tc`): cross-platform (Windows, macOS, Linux) two-panel file manager in Rust. Scope and roadmap: [README.md](README.md). Build the smallest version of a feature that does the core job; name skipped extras instead of building them.

Docs in the same change as the feature:

- F1 help (`crates/tc-gui/src/fmt/help.rs` `HELP_*`) is the reference: every key and its behavior.
- [README.md](README.md) is the overview: one line per feature (key, what it does, limits). No key tables, no per-key detail.

File operations touch user data. Never delete, overwrite or truncate without an explicit user action; on failure leave source intact, report the error, and clean up partial targets.

## Architecture

Layers flow inward: front ends and backends depend on core, never the reverse. Satellite crates (`tc-edit`, `tc-top`, `tc-rename`, `tc-ncdu`, `tc-find`) depend on `tc-core` and build after it in parallel with `tc-remote`/`tc-db`; `tc-core` never depends on them. When extracting a module, grep method calls on core types too (`side.rename()`), not only `crate::` paths, to find `pub(crate)` helpers.

- `crates/tc-core`: panels, file ops, VFS traits, sync. No UI deps.
- `crates/tc-archive`: archive browsing, extraction, packing and age encryption (re-exported as `tc_core::archive`). No UI deps.
- `crates/tc-edit`: syntax highlighting, viewer and editor. No UI deps.
- `crates/tc-top`: process monitor, local via `sysinfo` and remote via `tc-core` VFS. No UI deps.
- `crates/tc-rename`: multi-rename rules, planning and apply/undo via `tc-core` VFS. No UI deps.
- `crates/tc-ncdu`: Dir Size scan (local and remote) and treemap layout via `tc-core` VFS. No UI deps.
- `crates/tc-find`: recursive file search (local parallel walk and remote `find`/`grep`) via `tc-core` VFS. No UI deps.
- `crates/tc-remote`: SFTP / FTP / FTPS backends implementing `tc-core` VFS.
- `crates/tc-gui`: the egui app, binary `tc`. Library part: UI state (`app.rs` `Mode` state machine, `app/<feature>.rs`, `fmt.rs` help and rendering helpers), no drawing. Binary part: drawing, mouse and toolbar (`draw.rs` + `draw/<screen>.rs`, `keys.rs`).

Before editing a crate, read its `AGENTS.md` (`crates/tc-core/AGENTS.md`, `crates/tc-archive/AGENTS.md`, `crates/tc-gui/AGENTS.md`, `crates/tc-remote/AGENTS.md`): UI pitfalls, UI checks and the UI feature checklist live in the tc-gui one, remote pitfalls and `live_*` tests in the tc-remote one.

## Known Pitfalls

Each of these shipped as a bug once.

- HTTP calls (update check, Sentry, any new one): build the client with `tc_remote::update::agent()` (corporate proxy from `HTTPS_PROXY` or Windows Internet Options, OS cert store); never another HTTP crate (bare `ureq` agents are a clippy `disallowed_methods` error).
- Config files: write through `hotlist::save` (atomic, 0600, follows symlinks); never `fs::write`.
- Temp names: `.tc-tmp-*`; never remove a temp file tc did not create.
- Child processes (external editor, `ssh`, clipboard tools): wait or reap them; no zombies.
- Windows: `fs::rename` refuses to replace a read-only file (git objects); overwrite via `ops::rename_over`. File-op tests run on all three OSes in CI: no `#[cfg(unix)]` on a test unless the API is Unix-only.
- `#[cfg(unix)]` on a `use` must match every use of the name: an unconditional call needs an unconditional import (`props.rs` `step_key` broke the Windows build), a unix-only use needs the gated one (else unused-import warning). Linux `cargo check` hides both; CI runs Windows.
- Windows: pass shell commands raw to `cmd /C` (no Rust arg quoting).
- Archive entry names: Windows splits on `\` too, Unix keeps it literal. Normalize per platform before splitting or checking names (`archive.rs` `sanitize`), or a `a\b` file lands inside `a`.
- Read state (cursor name, selection) before replacing the data it points into (Dir Size rescan bug).
- Opening a FIFO blocks forever, sockets fail: read local file content through `ops::open_regular`; copies skip specials (`ops/copy.rs` `is_special`).

## Reference Code

`templates/` holds cloned reference repos (git-ignored, not scanned). Never edit them.

- `mc` (C, GPL-3), `doublecmd` (Pascal, GPL-2), `krusader` (C++/Qt, GPL-2+): UX, behavior, edge cases (encodings, VFS, SSH/FTP, panels). Re-implement idiomatically; do not transliterate. Ported code keeps license attribution.
- `yazi`, `btop`, `ncdu`: UX references for panels, processes, Dir Size. `templates/FEATURES-*.md` summarize each.
- `rea`: template for agent guidelines and repo tooling only.

## Tools

### CodeGraph (mandatory)

Tool usage comes with the MCP server; repo specifics:

- Files over 1000 lines: read ranges, never whole.
- Any failure (error, "files changed after last sync", "database disk image is malformed", stale results): `codegraph sync`, retry once, then grep. Stale lock: `codegraph unlock`. Last resort: `codegraph index`, then `git checkout codegraph.json` if `git status` shows it deleted.
- Templates: `projectPath: /code/tc/templates/<repo>`; no index yet: `codegraph init templates/<repo>`. Check how `mc` / `doublecmd` / `krusader` / `yazi` solve a problem before designing ours.

### Context7 (mandatory)

Before using a crate API new to this code, upgrading a crate, or a toolchain feature / CLI flag: `resolve-library-id` → `query-docs`, one concept per query. Not for APIs this code already uses. Key crates: egui/eframe, russh, russh-sftp, suppaftp, tokio, ropey, regex, zip, tar, sysinfo. Fallback: `docs.rs/<crate>/<version>`.

### SonarQube Cloud

Project `entorb_tc` ([.sonarcloud.properties](.sonarcloud.properties)), scans every push. Dashboard: <https://sonarcloud.io/project/overview?id=entorb_tc>. `scripts/get_sonar_issues.sh` → `tmp/sonar.json`.

- No new bugs, vulnerabilities, hotspots or smells; low duplication.
- Cognitive complexity max 30 (rust:S3776). Clippy counts lower than Sonar: near ~20 branches/nesting, extract match arms, loops, `let`-chains into helpers. Sonar counts nested closures: egui `show`/`ui.horizontal`/table `header`/`body` callbacks with branches go into `fn`s (tab bar, header, row, dropdown); `tick`-style `if let … return` chains go into `*_tick` helpers. New crates need `[lints] workspace = true`.
- Long `loop`/`while` bodies with several `if … continue` token branches (tokenizers, scanners): move each branch into a helper returning `bool`/`Option` before it passes ~25 (rust:S3776 hit `syntax::tokens`).
- `set_readonly(false)` / permission changes (rust:S2612) are flagged even in `#[cfg(windows)]` code: end the line with `// NOSONAR rust:S2612: <why>`.
- No wildcard imports (rust:S2208), also in `mod tests`/`mod mem`.
- Method paths, not trivial closures: `is_some_and(JoinHandle::is_finished)` (rust:S1612). Also `.and_then(std::ffi::OsStr::to_str)`, not `|e| e.to_str()`.
- Fix at the root cause; `NOSONAR` only for proven false positives (comment why).

## Rust Conventions

- Edition 2024, stable, Cargo workspace; small crates keep `cargo check` fast.
- Typed errors in libraries, context-rich at the binary edge. `unwrap`/`expect`/`panic!` outside tests and `unsafe` without `// SAFETY:` are clippy errors (workspace lints); a real invariant gets a scoped `#[allow]` with a one-line why.
- Prefer `std` and existing deps; `cargo add`, commit `Cargo.lock`.
- `Path`/`PathBuf`/`OsStr`, never assume UTF-8 names. Display formatting separate from identity values.
- Platform code behind `#[cfg(...)]`, one module per concern.

## Performance

Files and directories can be huge (multi-GB logs, 100k-entry dirs, slow mounts). Cost scales with what is on screen.

- Never read a whole file; stream and seek (`crates/tc-core/AGENTS.md`).
- Slow I/O (big dirs, copies, hashing, network) never on the UI thread: worker, progress, cancel.
- Bounded memory from file or network input. No per-frame I/O, sorting or allocation; render visible rows only.

## Development

- `cargo check` while editing; never `cargo build` to type-check.
- Parallel agents in git worktrees: give each its own `CARGO_TARGET_DIR` (the shared `/tmp/tc` mixes their `tc-core` builds: bogus "wrong argument count" errors); each costs ~2-4 GB disk, delete it afterwards.
- `cargo test -p <crate> <filter>` focused; full suite before finishing.
- `cargo fmt`, `cargo shear --fix`.
- `scripts/run_checks.sh` runs every `scripts/chk_*.sh`: pre-commit (`prek`, may auto-fix: re-run), fmt, clippy `-D warnings`, tests, shear, `cargo deny`
- Long compiler output: `| grep -E '^(error|warning)' | head`; fix the first error first.
- Commits: code only; the user commits `*.md` (README, AGENTS) separately, so a feature commit leaves its doc edits uncommitted on purpose.
- Advisory fix younger than the 7-day cooldown (`.cargo/config.toml`): `CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE=allow cargo update -p <crate> --precise <fixed>`; cargo has no per-crate exemption, the lockfile keeps the pin.

Tests:

- Unit tests for logic a later change could silently break (parsers, sorting, names/paths, file ops, undo, state transitions), next to the code. Behavior, not implementation; skip getters and drawing.
- Remote backends: every new or changed operation gets a `live_*` E2E test (`crates/tc-remote/AGENTS.md`).

## Definition of Done

1. `scripts/run_checks.sh` passes.
2. Non-trivial logic tested; remote changes have `live_*` tests; file ops follow `crates/tc-core/AGENTS.md`.
3. Context7 consulted for new crate APIs.
4. UI changes: follow the checklist in `crates/tc-gui/AGENTS.md`.

## Agent Efficiency

- Sub-agents only when the user asks for them (each starts cold and re-reads context). Then: cheapest model that fits, never above `opus`, never `fable`:
  - `haiku`: mechanical edits (labels, help/README text, renames, clear one-file fixes)
  - `sonnet`: routine multi-file changes following existing patterns
  - `opus`: new non-trivial logic (file ops, workers, parsers, undo), cross-crate design, hard bugs, reviews
  Same files (e.g. `app.rs`): sequential agents; parallel only for disjoint files. Prompts name the files and symbols to touch; code-finding or design prompts add: `codegraph_explore` first, Context7 for new crate APIs, read the crate's `AGENTS.md`.
